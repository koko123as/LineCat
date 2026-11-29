//! 工具 → 崩溃日志 on `App`'s side: the disconnect records `recorder` keeps, one opened in
//! 断连详情, and the app crash.

use crate::disconnects::{self, Record};
use crate::{crash_log, recorder, settings_view, App, SetSection};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, UNIX_EPOCH};

/// The records as last read off the UI thread, and the one 断连详情 shows.
#[derive(Default)]
struct Page {
    records: Vec<Record>,
    open: Option<i64>,
}

fn page() -> &'static Mutex<Page> {
    static P: OnceLock<Mutex<Page>> = OnceLock::new();
    P.get_or_init(Default::default)
}

fn offset(ms: i64) -> i64 {
    crate::requests_app::utc_offset(ms)
}

impl App {
    /// The newest of the crash log being written and the one the shell showed after a restart,
    /// with when it was written.
    fn crash_file(&self) -> Option<(PathBuf, i64)> {
        ["crash.txt", "crash-last.txt"]
            .iter()
            .filter_map(|name| {
                let path = self.home.join(name);
                let modified = std::fs::metadata(&path).ok()?.modified().ok()?;
                let ms = modified.duration_since(UNIX_EPOCH).ok()?.as_millis() as i64;
                Some((path, ms))
            })
            .max_by_key(|(_, ms)| *ms)
    }

    pub(crate) fn open_crash_log(self: &Arc<Self>) {
        self.open_page("crash-log");
        self.publish_crash_log();
    }

    /// Reads the records and the crash log off the UI thread; the exit is the one `hello` gave.
    pub(crate) fn publish_crash_log(self: &Arc<Self>) {
        self.spawn(|app| {
            page().lock().unwrap().records = recorder::records(&app.home);
            let exit = app.last_exit.lock().unwrap().clone();
            let exit_offset = exit.as_ref().map(|e| offset(e.timestamp)).unwrap_or(0);
            let exit = crash_log::exit_view(exit.as_ref(), exit_offset);
            let log = app
                .crash_file()
                .and_then(|(path, _)| std::fs::read_to_string(path).ok())
                .and_then(|t| crash_log::log_view(&t));
            app.ui(move |ui| {
                let exit = exit.unwrap_or_default();
                ui.set_crash_exit_has(!exit.reason.is_empty());
                ui.set_crash_exit_reason(exit.reason.into());
                ui.set_crash_exit_time(exit.time.into());
                ui.set_crash_exit_desc(exit.description.into());
                ui.set_crash_exit_crashed(exit.crashed);
                let log = log.unwrap_or_default();
                ui.set_crash_log_note(log.note().into());
                ui.set_crash_log_text(log.text.into());
            });
            app.publish_settings();
            app.publish_disconnect();
        });
    }

    pub(crate) fn crash_sections(&self, background: bool) -> Vec<SetSection> {
        let rows = page()
            .lock()
            .unwrap()
            .records
            .iter()
            .map(|r| {
                (
                    r.at,
                    disconnects::verdict(r).title,
                    disconnects::row_subtitle(r, &offset),
                )
            })
            .collect();
        settings_view::crash_log(rows, background)
    }

    fn opened_record(&self) -> Option<Record> {
        let page = page().lock().unwrap();
        let at = page.open?;
        page.records.iter().find(|r| r.at == at).cloned()
    }

    pub(crate) fn disconnect_sections(&self) -> Vec<SetSection> {
        let Some(r) = self.opened_record() else {
            return Vec::new();
        };
        let v = disconnects::verdict(&r);
        let time = crash_log::wall_time(r.at, offset(r.at));
        let time = if r.approx {
            format!("{time}（估计）")
        } else {
            time
        };
        settings_view::disconnect(
            vec![
                ("原因", v.title),
                ("断开时间", time),
                ("运行时长", disconnects::run_time(r.started_at, r.at)),
                ("运行模式", disconnects::mode_label(r.vpn).into()),
            ],
            &v.explain,
        )
    }

    pub(crate) fn open_disconnect(self: &Arc<Self>, at: i64) {
        page().lock().unwrap().open = Some(at);
        self.publish_disconnect();
        self.open_page("crash-disconnect");
    }

    fn publish_disconnect(self: &Arc<Self>) {
        let Some(r) = self.opened_record() else {
            return;
        };
        let clues = disconnects::verdict(&r)
            .clues
            .iter()
            .map(|c| format!("· {c}"))
            .collect::<Vec<_>>()
            .join("\n");
        let (log, note) = disconnects::log_view(&r, &offset);
        self.ui(move |ui| {
            ui.set_dc_clues(clues.into());
            ui.set_dc_log(log.into());
            ui.set_dc_log_note(note.into());
        });
    }

    pub(crate) fn crash_log_clicked(self: &Arc<Self>, id: &str) {
        match id {
            "copy" => self.spawn(|app| match app.crash_text() {
                Some((text, _)) => app.copy_to_clipboard(text),
                None => app.toast(crash_log::NO_LOG),
            }),
            "export" => self.spawn(|app| match app.crash_text() {
                Some((text, ms)) => {
                    app.save_text("导出崩溃日志", &crash_log::file_name(ms, offset(ms)), text)
                }
                None => app.toast(crash_log::NO_LOG),
            }),
            "clear" => self.confirm(
                "提示",
                "确定清除崩溃日志吗？".into(),
                "crash-clear",
                String::new(),
            ),
            "dc-copy" => {
                if let Some(r) = self.opened_record() {
                    self.copy_to_clipboard(disconnects::export_text(&r, &offset));
                }
            }
            "dc-export" => {
                if let Some(r) = self.opened_record() {
                    let name = disconnects::file_name(&r, &offset);
                    let text = disconnects::export_text(&r, &offset);
                    self.spawn(move |app| app.save_text("导出断连记录", &name, text));
                }
            }
            _ => {}
        }
    }

    /// The crash export: the last exit, then the whole crash log, and when it was written.
    fn crash_text(&self) -> Option<(String, i64)> {
        let (path, ms) = self.crash_file()?;
        let log = std::fs::read_to_string(path).ok()?;
        if log.trim().is_empty() {
            return None;
        }
        let exit = self.last_exit.lock().unwrap().clone();
        let exit_offset = exit.as_ref().map(|e| offset(e.timestamp)).unwrap_or(0);
        let exit = crash_log::exit_view(exit.as_ref(), exit_offset);
        Some((crash_log::export_text(exit.as_ref(), &log), ms))
    }

    /// Writes `text` where the user picks through the system's save dialog (UiBridge
    /// `file.save`), as the logs page's export does. Blocks; call it off the UI thread.
    fn save_text(self: &Arc<Self>, title: &str, name: &str, text: String) {
        let path = self.home.join("crash-export.txt");
        if let Err(e) = std::fs::write(&path, text) {
            self.alert(title, e.to_string());
            return;
        }
        let r = self.bridge().and_then(|b| {
            b.shell(
                "file.save",
                json!({"src": path.to_string_lossy(), "name": name}),
                Duration::from_secs(3600),
            )
        });
        let _ = std::fs::remove_file(&path);
        match r {
            Ok(r) if r.get("cancelled").and_then(Value::as_bool) == Some(true) => {}
            Ok(_) => self.alert("提示", "导出成功"),
            Err(e) => self.alert(title, e),
        }
    }

    pub(crate) fn clear_crash_log(self: &Arc<Self>) {
        self.spawn(|app| {
            let mut failed = None;
            for name in ["crash.txt", "crash-last.txt"] {
                match std::fs::remove_file(app.home.join(name)) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => failed = Some(e),
                    _ => {}
                }
            }
            match failed {
                Some(e) => app.toast(e.to_string()),
                None => app.toast("已清除"),
            }
            app.publish_crash_log();
        });
    }
}
