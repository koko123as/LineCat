//! The backup and restore page on `App`'s side: its sections, the WebDAV form, and backing
//! up or restoring locally or on the server. FlClash: lib/views/backup_and_restore.dart.

use crate::backup::{self, Dav, DavClient, RestoreOption};
use crate::panics::LockExt;
use crate::{ActionItem, App, AppWindow, SetRow, SetSection};
use serde_json::{json, Value};
use slint::{ModelRc, VecModel};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

/// The server's answer to the last ping (`DAVConnectionController`): None while checking.
fn connection() -> &'static Mutex<(Option<Dav>, Option<bool>)> {
    static C: OnceLock<Mutex<(Option<Dav>, Option<bool>)>> = OnceLock::new();
    C.get_or_init(|| Mutex::new((None, None)))
}

/// Where the restore being chosen reads from: true the server.
fn restore_remote() -> &'static Mutex<bool> {
    static R: OnceLock<Mutex<bool>> = OnceLock::new();
    R.get_or_init(|| Mutex::new(false))
}

/// `loadingRun`: one backup or restore at a time; a tap while one runs is ignored.
static RUNNING: AtomicBool = AtomicBool::new(false);

struct Running(Mutex<Option<Arc<App>>>);

impl Running {
    /// None, after telling the user, while another one runs.
    fn start(app: &Arc<App>) -> Option<Running> {
        let started = RUNNING
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok();
        if !started {
            app.toast("正在进行中，请稍候");
        }
        started.then(|| Running(Mutex::new(None)))
    }

    /// The page's loading bar shows `label` until this run ends.
    fn show(&self, app: &Arc<App>, label: &str) {
        app.mitm_loading(label);
        *self.0.locked() = Some(app.clone());
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        RUNNING.store(false, Ordering::SeqCst);
        if let Some(app) = self.0.locked().take() {
            app.mitm_loading("");
        }
    }
}

fn row(id: &str, kind: &str, title: &str, subtitle: &str) -> SetRow {
    SetRow {
        id: id.into(),
        kind: kind.into(),
        glyph: "".into(),
        title: title.into(),
        subtitle: subtitle.into(),
        on: false,
        enabled: true,
        lead: "".into(),
        chip: "".into(),
        trailing: "".into(),
        image: "".into(),
        invalid: false,
    }
}

fn section(title: &str, rows: Vec<SetRow>) -> SetSection {
    SetSection {
        title: title.into(),
        footer: "".into(),
        rows: ModelRc::new(VecModel::from(rows)),
    }
}

/// `BackupAndRestoreView`'s sections; `connected` is the last ping.
pub fn sections(settings: &crate::store::Settings, connected: Option<bool>) -> Vec<SetSection> {
    let remote = match &settings.dav {
        None => vec![row("dav-bind", "open", "暂无信息", "请绑定WebDAV")],
        Some(dav) => vec![
            row(
                "dav-edit",
                "open",
                &dav.user,
                match connected {
                    None => "连通性：检测中…",
                    Some(true) => "连通性：正常",
                    Some(false) => "连通性：失败",
                },
            ),
            row("dav-file", "value", "文件", &dav.file_name),
            row("dav-backup", "action", "备份", ""),
            row("dav-restore", "action", "恢复", ""),
        ],
    };
    vec![
        section("远程", remote),
        section(
            "本地",
            vec![
                row("local-backup", "action", "备份", ""),
                row("local-restore", "action", "恢复", ""),
            ],
        ),
        section(
            "选项",
            vec![SetRow {
                trailing: if settings.restore_override {
                    "覆盖"
                } else {
                    "兼容"
                }
                .into(),
                ..row("restore-strategy", "options", "恢复策略", "")
            }],
        ),
    ]
}

/// `WebDAVForm._validate`: the first problem, or "".
pub fn check_dav(uri: &str, user: &str, pass: &str) -> &'static str {
    if !backup::valid_uri(uri.trim()) {
        "请输入有效的WebDAV地址"
    } else if user.trim().is_empty() {
        "账号不能为空"
    } else if pass.is_empty() {
        "密码不能为空"
    } else {
        ""
    }
}

impl App {
    pub(crate) fn bind_backup(self: &Arc<Self>, ui: &AppWindow) {
        ui.on_dav_check(|u, a, p| check_dav(&u, &a, &p).into());
        let a = self.clone();
        ui.on_dav_submit(move |uri, user, pass| {
            a.update_dav(|d| {
                let mut dav = d.clone().unwrap_or_default();
                dav.uri = uri.trim().to_string();
                dav.user = user.trim().to_string();
                dav.password = pass.to_string();
                *d = Some(dav);
            })
        });
        let a = self.clone();
        ui.on_dav_delete(move || a.update_dav(|d| *d = None));
    }

    fn update_dav(self: &Arc<Self>, f: impl FnOnce(&mut Option<Dav>)) {
        {
            let mut store = self.store.locked();
            f(&mut store.state.settings.dav);
            store.save_later();
        }
        self.ping_dav();
    }

    /// `DAVConnectionController.update`: a ping when the credentials changed.
    pub(crate) fn ping_dav(self: &Arc<Self>) {
        let (dav, check) = {
            let s = &self.store.locked().state.settings;
            (s.dav.clone(), s.general.check_certificate)
        };
        let same = {
            let mut c = connection().locked();
            let strip = |d: &Option<Dav>| {
                d.clone().map(|d| Dav {
                    file_name: String::new(),
                    ..d
                })
            };
            let same = strip(&c.0) == strip(&dav) && c.1.is_some();
            if !same {
                *c = (dav.clone(), None);
            }
            same
        };
        self.publish_settings();
        if same {
            return;
        }
        if let Some(dav) = dav {
            self.spawn(move |app| {
                let ok = DavClient::new(&dav, check).ping();
                let mut c = connection().locked();
                if c.0.as_ref().map(|d| (&d.uri, &d.user, &d.password))
                    == Some((&dav.uri, &dav.user, &dav.password))
                {
                    c.1 = Some(ok);
                }
                drop(c);
                app.publish_settings();
            });
        }
    }

    /// A ping even with the same credentials, as after `checkCertificate` changes.
    pub(crate) fn reping_dav(self: &Arc<Self>) {
        connection().locked().1 = None;
        self.ping_dav();
    }

    pub(crate) fn backup_sections(&self, settings: &crate::store::Settings) -> Vec<SetSection> {
        sections(settings, connection().locked().1)
    }

    pub(crate) fn backup_clicked(self: &Arc<Self>, id: &str) {
        match id {
            "dav-bind" | "dav-edit" => {
                let dav = self.store.locked().state.settings.dav.clone();
                self.ui(move |ui| {
                    ui.set_dav_bound(dav.is_some());
                    let d = dav.unwrap_or_default();
                    ui.set_dav_uri(d.uri.into());
                    ui.set_dav_user(d.user.into());
                    ui.set_dav_pass(d.password.into());
                    ui.set_dav_open(true);
                });
            }
            "dav-file" => {
                let name = self
                    .store
                    .locked()
                    .state
                    .settings
                    .dav
                    .as_ref()
                    .map(|d| d.file_name.clone())
                    .unwrap_or_default();
                self.open_input("dav-file", "文件", "", &name);
                self.ui(|ui| ui.set_input_default(backup::DAV_FILE_NAME.into()));
            }
            "dav-backup" => self.run_backup(true),
            "local-backup" => self.run_backup(false),
            "dav-restore" | "local-restore" => {
                *restore_remote().locked() = id == "dav-restore";
                let items = vec![
                    ActionItem {
                        id: "restore-option:profiles".into(),
                        label: "仅恢复配置文件".into(),
                        enabled: true,
                        ..Default::default()
                    },
                    ActionItem {
                        id: "restore-option:all".into(),
                        label: "恢复所有数据".into(),
                        enabled: true,
                        ..Default::default()
                    },
                ];
                self.ui(move |ui| {
                    ui.set_choice_dialog(true);
                    ui.set_choice_title("恢复".into());
                    ui.set_choice_items(ModelRc::new(VecModel::from(items)));
                    ui.set_choice_open(true);
                });
            }
            "restore-strategy" => {
                let over = self.store.locked().state.settings.restore_override;
                let item = |id: &str, label: &str, checked: bool| ActionItem {
                    id: format!("restore-strategy:{id}").into(),
                    label: label.into(),
                    check: true,
                    checked,
                    enabled: true,
                    ..Default::default()
                };
                let items = vec![
                    item("compatible", "兼容", !over),
                    item("override", "覆盖", over),
                ];
                self.show_menu("恢复策略", items);
            }
            _ => {}
        }
    }

    pub(crate) fn set_dav_file(self: &Arc<Self>, name: &str) {
        let name = name.trim().to_string();
        if name.is_empty() {
            return;
        }
        self.update_dav(|d| {
            if let Some(d) = d {
                d.file_name = name;
            }
        });
    }

    pub(crate) fn set_restore_strategy(self: &Arc<Self>, over: bool) {
        {
            let mut store = self.store.locked();
            store.state.settings.restore_override = over;
            store.save_later();
        }
        self.publish_settings();
    }

    fn dav_client(&self) -> Result<DavClient, String> {
        let s = &self.store.locked().state.settings;
        s.dav
            .as_ref()
            .map(|d| DavClient::new(d, s.general.check_certificate))
            .ok_or_else(|| "请绑定WebDAV".to_string())
    }

    /// `_backupOnWebDAV` / `_backupOnLocal`.
    fn run_backup(self: &Arc<Self>, remote: bool) {
        let Some(running) = Running::start(self) else {
            return;
        };
        self.spawn(move |app| {
            running.show(&app, "正在备份…");
            let result = (|| -> Result<bool, String> {
                let core_home = app.core_home_or_home();
                let (dir, state) = {
                    let store = app.store.locked();
                    (store.dir.clone(), store.state.clone())
                };
                let bytes = backup::create(&dir, &state, &core_home)?;
                if remote {
                    app.dav_client()?.upload(bytes)?;
                    return Ok(true);
                }
                let path = app.store.locked().dir.join("backup.part.zip");
                std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
                let name = format!(
                    "SeasonCat_backup_{}.zip",
                    crate::date(crate::now_secs() as i64)
                );
                let r = app.shell_bridge().and_then(|b| {
                    b.shell(
                        "file.save",
                        json!({"src": path.to_string_lossy(), "name": name}),
                        Duration::from_secs(3600),
                    )
                });
                let _ = std::fs::remove_file(&path);
                Ok(r?.get("cancelled").and_then(Value::as_bool) != Some(true))
            })();
            match result {
                Ok(true) => app.toast("备份成功"),
                Ok(false) => {}
                Err(e) => app.alert("备份", e),
            }
        });
    }

    /// `_restoreOnWebDAV` / `_restoreOnLocal` once the option is picked.
    pub(crate) fn run_restore(self: &Arc<Self>, option: RestoreOption) {
        if self.read_only_refused() {
            return;
        }
        let Some(running) = Running::start(self) else {
            return;
        };
        let remote = *restore_remote().locked();
        self.spawn(move |app| {
            if remote {
                running.show(&app, "正在恢复…");
            }
            let result = (|| -> Result<Option<Restore>, String> {
                let bytes = if remote {
                    app.dav_client()?.download()?
                } else {
                    let path = app.store.locked().dir.join("restore.part.zip");
                    let r = app.shell_bridge()?.shell(
                        "file.open",
                        json!({"dest": path.to_string_lossy()}),
                        Duration::from_secs(3600),
                    )?;
                    if r.get("cancelled").and_then(Value::as_bool) == Some(true) {
                        return Ok(None);
                    }
                    running.show(&app, "正在恢复…");
                    let bytes = std::fs::read(&path).map_err(|e| e.to_string());
                    let _ = std::fs::remove_file(&path);
                    bytes?
                };
                let restored = backup::read(&bytes)?;
                // The agent waits meanwhile, so it writes no stale copy back over the restore.
                app.with_agent_paused(|| {
                    let written = (|| -> Result<Option<Restore>, String> {
                        let dir = app.store.locked().dir.clone();
                        let core_home = app.core_home_or_home();
                        let rule_dir = core_home.join(backup::RULE_SETS_DIR);
                        let profiles = dir.join("profiles");
                        let files = restored
                            .files
                            .iter()
                            .map(|(id, d)| (profiles.join(format!("{id}.yaml")), d))
                            .chain(
                                restored
                                    .mitm
                                    .iter()
                                    .map(|(p, d)| (core_home.join("mitm").join(p), d)),
                            )
                            .chain(restored.scripts.iter().map(|(id, d)| {
                                let name = format!("{id}.js");
                                (dir.join(backup::SCRIPTS_DIR).join(name), d)
                            }))
                            .chain(
                                restored
                                    .rule_sets
                                    .iter()
                                    .map(|(n, d)| (rule_dir.join(n), d)),
                            );
                        put_files(files.collect())?;
                        for (name, _) in &restored.rule_sets {
                            let _ = std::fs::remove_file(rule_dir.join(format!("{name}.mrs")));
                        }
                        let (gone, port) = {
                            let mut store = app.store.locked();
                            let previous = store.state.settings.rule_sets.clone();
                            let over = store.state.settings.restore_override;
                            let patch = restored.settings_patch.as_ref();
                            backup::apply_with(
                                &mut store.state,
                                restored.state,
                                patch,
                                option,
                                over,
                            );
                            store.save();
                            let kept = &store.state.settings.rule_sets;
                            let gone: Vec<String> = previous
                                .iter()
                                .filter(|p| !kept.iter().any(|k| k.file_name() == p.file_name()))
                                .map(|p| p.file_name())
                                .collect();
                            (gone, store.state.settings.general.mixed_port)
                        };
                        // `_clearReplacedProviderCaches`.
                        for file in gone {
                            let _ = std::fs::remove_file(rule_dir.join(&file));
                            let _ = std::fs::remove_file(rule_dir.join(format!("{file}.mrs")));
                        }
                        let reset = (option == RestoreOption::All)
                            .then_some(restored.mixed_port_reset)
                            .flatten();
                        Ok(Some(Restore { reset, port }))
                    })();
                    (written, false)
                })
            })();
            match result {
                Ok(Some(Restore { reset, port })) => {
                    app.toast("恢复成功");
                    if let Some(value) = reset {
                        app.alert("恢复", format!("混合端口不能是 {value}，已恢复为 {port}"));
                    }
                    app.after_restore();
                }
                Ok(None) => {}
                Err(e) => app.alert("恢复", e),
            }
        });
    }

    fn after_restore(self: &Arc<Self>) {
        let settings = self.store.locked().state.settings.clone();
        let hidden = settings.general.hidden;
        self.refresh_profiles();
        self.publish_settings();
        self.ping_dav();
        self.ui(move |ui| {
            crate::apply_theme(&ui, &settings);
            crate::editor_app::show_style(&ui, &settings);
            ui.set_mode(settings.mode);
        });
        self.apply_hidden(hidden);
        self.sync_log_feed();
        self.sync_request_feed();
        self.publish_dashboard_widgets();
        self.resubscribe_traffic();
        // Forced: the restored rule sets and provider profiles keep their paths, which the
        // digest and the Core (its file polling off) would both take as unchanged.
        self.reapply_forced();
        self.sync_tailnet();
        // `_restoreMitmModules`.
        self.spawn(|app| {
            app.recheck_module_consent();
            app.clean_module_files();
            app.auto_update_modules();
        });
    }
}

struct Restore {
    reset: Option<String>,
    port: i64,
}

/// `_copyStagedFiles`: every file goes in, or a failed one puts back what the others replaced.
fn put_files(files: Vec<(PathBuf, &Vec<u8>)>) -> Result<(), String> {
    let mut written: Vec<(&Path, Option<Vec<u8>>)> = Vec::new();
    for (target, data) in &files {
        let before = std::fs::read(target).ok();
        let put = target
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|_| std::fs::write(target, data));
        written.push((target.as_path(), before));
        if let Err(e) = put {
            for (path, before) in written.into_iter().rev() {
                let _ = match before {
                    Some(bytes) => std::fs::write(path, bytes),
                    None => std::fs::remove_file(path),
                };
            }
            return Err(e.to_string());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dav_form_checks_each_field() {
        assert_eq!(check_dav("dav", "u", "p"), "请输入有效的WebDAV地址");
        assert_eq!(check_dav("https://d.example", " ", "p"), "账号不能为空");
        assert_eq!(check_dav("https://d.example", "u", ""), "密码不能为空");
        assert_eq!(check_dav("https://d.example", "u", "p"), "");
    }

    #[test]
    fn sections_follow_the_binding() {
        let mut s = crate::store::Settings::default();
        let ids = |v: &Vec<SetSection>| -> Vec<String> {
            use slint::Model;
            v.iter()
                .flat_map(|s| s.rows.iter().map(|r| r.id.to_string()).collect::<Vec<_>>())
                .collect()
        };
        assert_eq!(
            ids(&sections(&s, None)),
            [
                "dav-bind",
                "local-backup",
                "local-restore",
                "restore-strategy"
            ]
        );
        s.dav = Some(Dav::default());
        let v = sections(&s, Some(false));
        assert_eq!(
            ids(&v)[..4],
            ["dav-edit", "dav-file", "dav-backup", "dav-restore"]
        );
    }
}
