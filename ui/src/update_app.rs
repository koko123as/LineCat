//! The self update (FlClash: lib/providers/actions/common.dart): `checkUpdateResultHandle`,
//! `testUpdateDownload`, `_downloadUpdate`, `cancelUpdateDownload`, `discardUpdate` and
//! `installUpdate`, with the download's state shown on the live status deck.

use crate::live_status::Status;
use crate::panics::LockExt;
use crate::settings_app::Effect;
use crate::update::{self, Failure, Version};
use crate::{profile, App};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// `_releasesPerPage` and `_releasePages`.
const PER_PAGE: u32 = 100;
const PAGES: u32 = 5;
/// The installer waits on the user's confirmation.
const INSTALL: Duration = Duration::from_secs(600);

#[derive(Default)]
pub(crate) struct Download {
    cancel: Option<Arc<AtomicBool>>,
    ready: Option<(String, PathBuf)>,
}

pub(crate) fn agent() -> ureq::Agent {
    profile::app_agent("")
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_per_read(Some(Duration::from_secs(60)))
        .http_status_as_error(false)
        .build()
        .into()
}

pub(crate) fn get(
    agent: &ureq::Agent,
    url: &str,
) -> Result<ureq::http::Response<ureq::Body>, String> {
    agent
        .get(url)
        .header("User-Agent", profile::USER_AGENT)
        .call()
        .map_err(|e| e.to_string())
}

/// `releaseDio`: what it fetches is installed, so the certificate is always checked.
fn release_agent(url: &str) -> ureq::Agent {
    profile::app_agent(url)
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_per_read(Some(Duration::from_secs(60)))
        .http_status_as_error(false)
        .tls_config(crate::store::tls_config_for(true))
        .build()
        .into()
}

/// Keeps a late `clearUpdateDownloads` from removing a download that started after it.
static CLEARING: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// `newestOfAllReleases`, falling back to the release feed once the API cannot answer.
fn newest_release() -> Result<(String, String), String> {
    match newest_listed() {
        Err(Listing::Unanswered(e)) => newest_in_feed().map_err(|f| format!("{e}；{f}")),
        Err(Listing::Missing(e)) => Err(e),
        Ok(found) => Ok(found),
    }
}

enum Listing {
    /// The request failed or was refused (`DioException`).
    Unanswered(String),
    /// The list answered but holds no release of this line.
    Missing(String),
}

fn newest_in_feed() -> Result<(String, String), String> {
    let agent = agent();
    let url = format!("https://github.com/{}/releases.atom", update::REPOSITORY);
    let mut response = get(&agent, &url).map_err(|e| format!("检查更新失败：{e}"))?;
    if response.status() != 200 {
        return Err(format!("检查更新失败：HTTP {}", response.status().as_u16()));
    }
    let feed = response
        .body_mut()
        .with_config()
        .limit(4 << 20)
        .read_to_string()
        .map_err(|e| format!("检查更新失败：{e}"))?;
    let head: ureq::Agent = profile::app_agent("")
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .http_status_as_error(false)
        .max_redirects(0)
        .build()
        .into();
    for tag in update::feed_candidates(&update::release_tags_of_feed(&feed)) {
        let sums = update::asset_url(&tag, &update::checksums_name(&tag));
        let status = head
            .head(&sums)
            .header("User-Agent", profile::USER_AGENT)
            .call()
            .map_err(|e| format!("检查更新失败：{e}"))?
            .status()
            .as_u16();
        match status {
            404 => continue,
            s if s < 400 => return Ok((tag, String::new())),
            s => return Err(format!("检查更新失败：HTTP {s}")),
        }
    }
    Err("检查更新失败：没有可用的版本".into())
}

fn newest_listed() -> Result<(String, String), Listing> {
    let agent = agent();
    for page in 1..=PAGES {
        let url = format!(
            "https://api.github.com/repos/{}/releases?per_page={PER_PAGE}&page={page}",
            update::REPOSITORY
        );
        let mut response =
            get(&agent, &url).map_err(|e| Listing::Unanswered(format!("检查更新失败：{e}")))?;
        if response.status() != 200 {
            return Err(Listing::Unanswered(format!(
                "检查更新失败：HTTP {}",
                response.status().as_u16()
            )));
        }
        let list: Value = response
            .body_mut()
            .with_config()
            .limit(16 << 20)
            .read_to_string()
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .ok_or_else(|| Listing::Unanswered("检查更新失败".to_string()))?;
        if let Some(tag) = update::newest_of(&list) {
            let notes = list
                .as_array()
                .into_iter()
                .flatten()
                .find(|r| r.get("tag_name").and_then(Value::as_str) == Some(tag.as_str()))
                .and_then(|r| r.get("body")?.as_str())
                .unwrap_or("")
                .to_string();
            return Ok((tag, notes));
        }
        if list.as_array().map_or(0, Vec::len) < PER_PAGE as usize {
            break;
        }
    }
    Err(Listing::Missing("检查更新失败：没有可用的版本".into()))
}

/// `downloadVerifiedRelease`: the checksums first, then the file, checked against them.
fn download_verified(
    tag: &str,
    name: &str,
    dir: &Path,
    cancel: &AtomicBool,
    mut progress: impl FnMut(u64, u64),
) -> Result<PathBuf, Failure> {
    let failed = |e: String| Failure::Failed(e);
    let sums_name = update::checksums_name(tag);
    let mut sums = release_get(tag, &sums_name)?;
    let sums = sums
        .body_mut()
        .read_to_string()
        .map_err(|e| failed(format!("{sums_name}：{}", update::network_message(&e))))?;
    let expected = update::checksum(&sums, name).ok_or(Failure::Missing)?;
    if cancel.load(Ordering::SeqCst) {
        return Err(Failure::Cancelled);
    }
    let response = release_get(tag, name)?;
    let total = response
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok()?.parse::<u64>().ok())
        .unwrap_or(0);
    let path = dir.join(name);
    let write = |e: std::io::Error| failed(format!("无法写入更新文件 {name}：{e}"));
    let mut file = std::fs::File::create(&path).map_err(write)?;
    let mut reader = response.into_body().into_reader();
    let mut buf = vec![0u8; 1 << 16];
    let (mut received, mut shown) = (0u64, 0u64);
    let step = update::progress_step(total);
    loop {
        if cancel.load(Ordering::SeqCst) {
            return Err(Failure::Cancelled);
        }
        let n = reader.read(&mut buf).map_err(|e| {
            let reason = update::network_message(&ureq::Error::from(e));
            failed(format!("{name}：{reason}"))
        })?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n]).map_err(write)?;
        received += n as u64;
        if received - shown >= step || received == total {
            shown = received;
            progress(received, total);
        }
    }
    if total > 0 && received < total {
        return Err(failed(format!(
            "{name}：下载不完整（{received} / {total} 字节）"
        )));
    }
    file.sync_all().map_err(write)?;
    drop(file);
    let bytes =
        std::fs::read(&path).map_err(|e| failed(format!("无法读取下载的文件 {name}：{e}")))?;
    if update::hex(&crate::mitm::sha256(&bytes)) != expected {
        return Err(Failure::NotVerified);
    }
    Ok(path)
}

/// A release file through `releaseDio`; 404 is `ReleaseFileMissingException`.
fn release_get(tag: &str, file: &str) -> Result<ureq::http::Response<ureq::Body>, Failure> {
    let url = update::asset_url(tag, file);
    let response = release_agent(&url)
        .get(&url)
        .header("User-Agent", update::BROWSER_UA)
        .call()
        .map_err(|e| Failure::Failed(format!("{file}：{}", update::network_message(&e))))?;
    match response.status().as_u16() {
        200 => Ok(response),
        404 => Err(Failure::Missing),
        code => Err(Failure::Failed(format!(
            "{file}：{}",
            update::http_status_message(code)
        ))),
    }
}

impl App {
    fn update_dir(&self) -> PathBuf {
        self.store.locked().dir.join("update")
    }

    /// `clearUpdateDownloads`, off the calling thread; skipped once a download is under way.
    pub(crate) fn clear_update_downloads(self: &Arc<Self>) {
        self.spawn(|app| {
            let _clearing = CLEARING.locked();
            if app.update.locked().cancel.is_none() {
                app.clear_update_downloads_now();
            }
        });
    }

    fn clear_update_downloads_now(self: &Arc<Self>) {
        let _ = std::fs::remove_dir_all(self.update_dir());
        if let Ok(bridge) = self.shell_bridge() {
            if let Err(e) = bridge.shell("update.clear", json!({}), crate::CALL) {
                self.log_warning(format!("Update downloads not cleared: {e}"));
            }
        }
    }

    fn set_update(self: &Arc<Self>, status: Option<Status>) {
        self.live.locked().update = status;
        self.publish_live();
    }

    /// `checkForUpdate` then `checkUpdateResultHandle`.
    pub(crate) fn check_update(self: &Arc<Self>, by_user: bool) {
        self.ui(|ui| ui.set_update_checking(true));
        self.spawn(move |app| {
            // Before the bridge's hello the version is unknown, and every release would look new.
            let installed = app.app_version.locked().clone();
            let Some(installed) = Version::parse(&installed) else {
                app.ui(|ui| ui.set_update_checking(false));
                if by_user {
                    app.toast("应用版本未知，请稍后再试");
                }
                return;
            };
            let newest = newest_release();
            app.ui(|ui| ui.set_update_checking(false));
            match newest {
                Ok((tag, notes)) => {
                    let newer = Version::parse(&tag).is_some_and(|v| v > installed);
                    if newer {
                        app.offer_update(&tag, &notes, by_user);
                    } else if by_user {
                        app.alert("检查更新", "当前应用已经是最新版了");
                    }
                }
                Err(e) if by_user => app.toast(e),
                Err(e) => app.log_warning(format!("checkForUpdate failed: {e}")),
            }
        });
    }

    fn offer_update(self: &Arc<Self>, tag: &str, notes: &str, by_user: bool) {
        let o = update::offer(tag, notes, update::self_update_arch().is_some(), by_user);
        let arg = format!("{}{tag}", if by_user { "user:" } else { "auto:" });
        self.confirm_labeled(
            "发现新版本",
            o.text,
            "update-offer",
            arg,
            (o.yes, o.no, false),
        );
    }

    pub(crate) fn update_confirmed(self: &Arc<Self>, action: &str, arg: &str, yes: bool) {
        match (action, yes) {
            ("update-offer", _) => {
                let (by_user, tag) = match arg.split_once(':') {
                    Some((who, tag)) => (who == "user", tag.to_string()),
                    None => return,
                };
                if yes {
                    match update::self_update_arch() {
                        Some(arch) => {
                            self.download_update(tag.clone(), update::asset_name(&tag, arch))
                        }
                        None => self.open_release_page(&tag),
                    }
                } else if !by_user {
                    self.update_settings(Effect::None, |s| s.auto_check_update = false);
                }
            }
            ("update-failed", true) => self.open_release_page(arg),
            _ => {}
        }
    }

    fn open_release_page(self: &Arc<Self>, tag: &str) {
        let url = update::release_page(tag);
        self.spawn(move |app| {
            if let Err(e) = app
                .shell_bridge()
                .and_then(|b| b.shell("url.open", json!({"url": url}), crate::CALL))
            {
                app.toast(e);
            }
        });
    }

    /// `testUpdateDownload`: the newest release even when it is not newer.
    pub(crate) fn test_update_download(self: &Arc<Self>) {
        let Some(arch) = update::self_update_arch() else {
            return;
        };
        if self.live.locked().update.is_some() {
            return;
        }
        self.ui(|ui| ui.set_update_checking(true));
        self.spawn(move |app| {
            let newest = newest_release();
            app.ui(|ui| ui.set_update_checking(false));
            match newest {
                Ok((tag, _)) => app.download_update(tag.clone(), update::asset_name(&tag, arch)),
                Err(e) => app.toast(e),
            }
        });
    }

    /// `_downloadUpdate`.
    fn download_update(self: &Arc<Self>, tag: String, name: String) {
        let cancel = Arc::new(AtomicBool::new(false));
        {
            let mut live = self.live.locked();
            if live.update.is_some() {
                return;
            }
            live.update = Some(Status::Downloading {
                tag: tag.clone(),
                received: 0,
                total: 0,
            });
        }
        *self.update.locked() = Download {
            cancel: Some(cancel.clone()),
            ready: None,
        };
        self.publish_live();
        self.toast(update::STARTED);
        self.spawn(move |app| {
            {
                let _clearing = CLEARING.locked();
                app.clear_update_downloads_now();
            }
            let dir = app.update_dir();
            let result = std::fs::create_dir_all(&dir)
                .map_err(|e| Failure::Failed(format!("无法创建更新目录：{e}")))
                .and_then(|_| {
                    download_verified(&tag, &name, &dir, &cancel, |received, total| {
                        app.set_update(Some(Status::Downloading {
                            tag: tag.clone(),
                            received: received as i64,
                            total: total as i64,
                        }));
                    })
                });
            {
                let mut d = app.update.locked();
                if d.cancel.as_ref().is_some_and(|c| Arc::ptr_eq(c, &cancel)) {
                    d.cancel = None;
                }
            }
            match result {
                Ok(path) => {
                    app.update.locked().ready = Some((tag.clone(), path));
                    app.set_update(Some(Status::Ready { tag }));
                    app.toast(update::READY);
                }
                Err(failure) => {
                    app.set_update(None);
                    {
                        let _clearing = CLEARING.locked();
                        app.clear_update_downloads_now();
                    }
                    match failure {
                        Failure::Cancelled => {}
                        Failure::Missing => {
                            app.open_release_page(&tag);
                            app.toast(update::FILE_MISSING);
                        }
                        ref other => {
                            let message = other.message().unwrap_or_default();
                            let line = message.replace('\n', " ");
                            app.log_warning(format!("Update download failed: {line}"));
                            app.show_update_failure(&tag, &message);
                        }
                    }
                }
            }
        });
    }

    /// `cancelUpdateDownload`.
    pub(crate) fn cancel_update_download(&self) {
        if let Some(c) = &self.update.locked().cancel {
            c.store(true, Ordering::SeqCst);
        }
    }

    /// `discardUpdate`.
    pub(crate) fn discard_update(self: &Arc<Self>) {
        if self.update.locked().ready.take().is_none() {
            return;
        }
        self.set_update(None);
        self.clear_update_downloads();
    }

    /// `installUpdate` on Android: the shell commits a PackageInstaller session.
    pub(crate) fn install_update(self: &Arc<Self>) {
        let Some((tag, path)) = self.update.locked().ready.take() else {
            return;
        };
        self.set_update(None);
        self.spawn(move |app| {
            let status = app.shell_bridge().and_then(|b| {
                b.shell(
                    "update.install",
                    json!({"path": path.to_string_lossy()}),
                    INSTALL,
                )
            });
            let reason = match status {
                Ok(r) => r
                    .get("status")
                    .and_then(Value::as_i64)
                    .filter(|s| update::install_failed(*s))
                    .map(update::install_status),
                Err(e) => Some(e),
            };
            if reason.is_none() {
                app.clear_update_downloads();
            }
            if let Some(reason) = reason {
                let kept = {
                    let mut live = app.live.locked();
                    let idle = live.update.is_none();
                    if idle {
                        live.update = Some(Status::Ready { tag: tag.clone() });
                        app.update.locked().ready = Some((tag.clone(), path));
                    }
                    idle
                };
                if kept {
                    app.publish_live();
                }
                app.log_warning(format!("Package install failed: {reason}"));
                let message = format!("{}\n{reason}", update::INSTALL_FAILED);
                app.show_update_failure(&tag, &message);
            }
        });
    }

    fn show_update_failure(self: &Arc<Self>, tag: &str, message: &str) {
        self.confirm_labeled(
            update::FAILED,
            message.to_string(),
            "update-failed",
            tag.to_string(),
            (update::GO_DOWNLOAD, "", false),
        );
    }

    fn log_warning(self: &Arc<Self>, text: String) {
        self.push_log(&json!({
            "level": "warning",
            "time": 0,
            "text": text,
        }));
    }
}
