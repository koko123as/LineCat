//! 设置 → 常规 → 内核: checks koko123as/concord-kite for a newer Concord build, compares
//! its schema with the APK's, downloads and verifies it into `files/kernel/pending`, and
//! restarts the app so KernelLoader (android/core) loads it.

use crate::kernel::{self, Loaded, Manifest, Report, Verdict};
use crate::panics::LockExt;
use crate::update_app::{agent, get};
use crate::{ActionItem, App, SetRow};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The release on offer while its dialog or download is open, and the download's progress.
struct Pending {
    tag: String,
    manifest: Manifest,
    api: String,
    size: u64,
}

static OFFER: Mutex<Option<Pending>> = Mutex::new(None);
static BUSY: Mutex<Option<String>> = Mutex::new(None);
static CANCEL: AtomicBool = AtomicBool::new(false);
const CANCELLED: &str = "已取消";
static RESUME: AtomicBool = AtomicBool::new(false);

fn read_body(response: ureq::http::Response<ureq::Body>, limit: u64) -> Result<String, String> {
    let mut response = response;
    if response.status() != 200 {
        return Err(format!("HTTP {}", response.status().as_u16()));
    }
    response
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_string()
        .map_err(|e| e.to_string())
}

/// The newest `kernel-*` release's tag and the library's size, from the API, or from the
/// `releases/latest` redirect once the API refuses (60 requests an hour per address).
fn newest_tag(agent: &ureq::Agent) -> Result<(String, u64), String> {
    let url = format!(
        "https://api.github.com/repos/{}/releases/latest",
        kernel::REPOSITORY
    );
    let response = get(agent, &url)?;
    if response.status() != 200 {
        return newest_tag_by_redirect(agent);
    }
    let release: Value =
        serde_json::from_str(&read_body(response, 4 << 20)?).map_err(|e| e.to_string())?;
    let tag = release
        .get("tag_name")
        .and_then(Value::as_str)
        .filter(|t| t.starts_with("kernel-"))
        .ok_or("没有可用的内核")?
        .to_string();
    let size = release
        .get("assets")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|a| a.get("name").and_then(Value::as_str) == Some(kernel::LIBRARY))
        .and_then(|a| a.get("size")?.as_u64())
        .ok_or("这个版本没有 arm64 内核")?;
    Ok((tag, size))
}

fn newest_tag_by_redirect(agent: &ureq::Agent) -> Result<(String, u64), String> {
    let head: ureq::Agent = crate::profile::app_agent("")
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .http_status_as_error(false)
        .max_redirects(0)
        .build()
        .into();
    let url = format!("https://github.com/{}/releases/latest", kernel::REPOSITORY);
    let response = head
        .head(&url)
        .header("User-Agent", crate::profile::USER_AGENT)
        .call()
        .map_err(|e| e.to_string())?;
    let tag = response
        .headers()
        .get("location")
        .and_then(|v| v.to_str().ok())
        .and_then(|l| l.rsplit_once("/releases/tag/"))
        .map(|(_, t)| t.to_string())
        .filter(|t| t.starts_with("kernel-"))
        .ok_or_else(|| format!("HTTP {}", response.status().as_u16()))?;
    let library = agent
        .head(&kernel::release_url(&tag, kernel::LIBRARY))
        .header("User-Agent", crate::profile::USER_AGENT)
        .call()
        .map_err(|e| e.to_string())?;
    if library.status() != 200 {
        return Err("这个版本没有 arm64 内核".into());
    }
    let size = library
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok()?.parse::<u64>().ok())
        .unwrap_or(0);
    Ok((tag, size))
}

/// How many commits `head` has that `base` lacks, from GitHub's compare; None when it cannot say.
fn ahead_by(agent: &ureq::Agent, base: &str, head: &str) -> Option<u64> {
    if base.is_empty() || head.is_empty() {
        return None;
    }
    let url = format!(
        "https://api.github.com/repos/{}/compare/{base}...{head}?per_page=1",
        kernel::REPOSITORY
    );
    let body = read_body(get(agent, &url).ok()?, 16 << 20).ok()?;
    kernel::ahead_by(&serde_json::from_str(&body).ok()?)
}

/// The newest `kernel-*` release: its tag, the library's size and the parsed manifest.
fn newest() -> Result<(String, u64, Manifest, String), String> {
    let agent = agent();
    let (tag, size) = newest_tag(&agent)?;
    let manifest = read_body(
        get(&agent, &kernel::release_url(&tag, kernel::MANIFEST))?,
        1 << 20,
    )?;
    let manifest = serde_json::from_str::<Value>(&manifest)
        .ok()
        .as_ref()
        .and_then(Manifest::parse)
        .ok_or("内核清单无效")?;
    let api = read_body(
        get(&agent, &kernel::release_url(&tag, kernel::API))?,
        16 << 20,
    )?;
    if crate::update::hex(&crate::mitm::sha256(api.as_bytes())) != manifest.api_sha256 {
        return Err("接口描述校验失败".into());
    }
    Ok((tag, size, manifest, api))
}

fn download(tag: &str, path: &Path, mut progress: impl FnMut(u64, u64)) -> Result<(), String> {
    let response = get(&agent(), &kernel::release_url(tag, kernel::LIBRARY))?;
    if response.status() != 200 {
        return Err(format!("HTTP {}", response.status().as_u16()));
    }
    let total = response
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok()?.parse::<u64>().ok())
        .unwrap_or(0);
    let mut file = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let mut reader = response.into_body().into_reader();
    let mut buf = vec![0u8; 1 << 16];
    let mut received = 0u64;
    loop {
        if CANCEL.load(Ordering::SeqCst) {
            return Err(CANCELLED.into());
        }
        let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        received += n as u64;
        progress(received, total);
    }
    file.sync_all().map_err(|e| e.to_string())
}

/// A kernel's commit time, which its release is built from, as local "yyyy-MM-dd HH:mm".
fn released(secs: i64) -> Option<String> {
    if secs <= 0 {
        return None;
    }
    let full = crate::full_time(secs * 1000);
    full.get(..16).map(str::to_string)
}

fn percent(received: u64, total: u64) -> String {
    if total == 0 {
        return format!("下载中 {}", crate::size(received as i64));
    }
    format!("下载中 {}%", received * 100 / total)
}

impl App {
    fn kernel_dir(&self) -> PathBuf {
        self.home.join("kernel")
    }

    fn kernel_loaded(&self) -> Loaded {
        std::fs::read_to_string(self.kernel_dir().join("loaded.json"))
            .map(|t| Loaded::parse(&t))
            .unwrap_or_default()
    }

    fn kernel_pending_manifest(&self) -> Option<Manifest> {
        let text =
            std::fs::read_to_string(self.kernel_dir().join("pending").join(kernel::MANIFEST));
        serde_json::from_str::<Value>(&text.ok()?)
            .ok()
            .as_ref()
            .and_then(Manifest::parse)
    }

    fn kernel_pending(&self) -> Option<Manifest> {
        let library = self.kernel_dir().join("pending").join("libconcord.so");
        library
            .is_file()
            .then(|| self.kernel_pending_manifest())
            .flatten()
    }

    /// The pending kernel, once a half-written one or the kernel already running is cleared.
    fn kernel_pending_checked(self: &Arc<Self>) -> Option<Manifest> {
        let dir = self.kernel_dir().join("pending");
        if !dir.exists() {
            return None;
        }
        let manifest = self.kernel_pending_manifest();
        let library = dir.join("libconcord.so").is_file();
        let running = self.kernel_loaded().running().0;
        if kernel::pending_stale(manifest.as_ref(), library, &running) {
            let _ = std::fs::remove_dir_all(&dir);
            self.publish_settings();
            return None;
        }
        manifest
    }

    fn set_kernel_busy(self: &Arc<Self>, text: Option<String>) {
        *BUSY.locked() = text;
        self.publish_settings();
    }

    /// The rows the 内核 section opens with.
    pub(crate) fn kernel_rows(&self) -> Vec<SetRow> {
        let loaded = self.kernel_loaded();
        let (commit, time) = loaded.running();
        let pending = self.kernel_pending();
        let subtitle = if let Some(busy) = BUSY.locked().clone() {
            busy
        } else if let Some(p) = &pending {
            format!("{} 已下载，重启后生效", kernel::short(&p.upstream))
        } else if self.kernel_dropped() {
            "已改回自带内核，重启后生效".to_string()
        } else if loaded.fallback.is_some() {
            "下载的内核未能启动".to_string()
        } else {
            released(time)
                .map(|t| format!("发布于 {t}"))
                .unwrap_or_default()
        };
        let title = format!("内核版本 {}", kernel::short(&commit));
        vec![crate::settings_view::open_row("kernel", &title, &subtitle)]
    }

    /// The downloaded kernel still runs, but its files are gone, so the next start is the APK's.
    fn kernel_dropped(&self) -> bool {
        self.kernel_loaded().downloaded
            && !self
                .kernel_dir()
                .join("active")
                .join("libconcord.so")
                .is_file()
    }

    fn kernel_after_restart(&self) -> (String, i64) {
        if self.kernel_dropped() {
            return (kernel::BUNDLED_COMMIT.to_string(), kernel::bundled_time());
        }
        self.kernel_loaded().running()
    }

    pub(crate) fn kernel_tapped(self: &Arc<Self>) {
        if BUSY.locked().is_some() {
            if OFFER.locked().is_some() {
                self.confirm_labeled(
                    "取消下载",
                    "停止下载这个内核？".into(),
                    "kernel-cancel",
                    String::new(),
                    ("停止", "继续", true),
                );
            }
            return;
        }
        if self.kernel_loaded().downloaded || self.kernel_pending().is_some() {
            let item = |id: &str, label: &str| ActionItem {
                id: format!("kernel-menu:{id}").into(),
                label: label.into(),
                enabled: true,
                ..Default::default()
            };
            self.show_menu(
                "内核版本",
                vec![
                    item("update", "检查更新"),
                    item("restore", "回退到自带内核"),
                ],
            );
            return;
        }
        self.kernel_check();
    }

    pub(crate) fn kernel_menu_picked(self: &Arc<Self>, value: &str) {
        match value {
            "update" => self.kernel_check(),
            "restore" => self.kernel_restore_tapped(),
            _ => {}
        }
    }

    fn kernel_check(self: &Arc<Self>) {
        let pending = self.kernel_pending_checked();
        self.set_kernel_busy(Some("正在检查…".into()));
        self.spawn(move |app| {
            let found = newest();
            let (tag, size, manifest, api) = match found {
                Ok(found) => found,
                Err(e) => {
                    app.set_kernel_busy(None);
                    match &pending {
                        Some(p) => app.ask_kernel_restart(p),
                        None => app.toast(format!("检查内核更新失败：{e}")),
                    }
                    return;
                }
            };
            let base = match &pending {
                Some(p) => (p.upstream.clone(), p.time),
                None => app.kernel_after_restart(),
            };
            let ahead = if base.0 == manifest.upstream {
                None
            } else {
                ahead_by(&agent(), &base.0, &manifest.upstream)
            };
            app.set_kernel_busy(None);
            let verdict = kernel::verdict(&manifest, &base, ahead);
            if verdict == Verdict::Current {
                match &pending {
                    Some(p) => app.ask_kernel_restart(p),
                    None => app.toast("内核已是最新"),
                }
                return;
            }
            let report = match serde_json::from_str::<Value>(&api) {
                Ok(new) => {
                    let old: Value = serde_json::from_str(kernel::BUNDLED_API).unwrap_or_default();
                    kernel::compare(&old, &new)
                }
                Err(_) => {
                    app.toast("检查内核更新失败：接口描述无效");
                    return;
                }
            };
            app.offer_kernel(tag, size, manifest, api, &report, verdict);
        });
    }

    fn offer_kernel(
        self: &Arc<Self>,
        tag: String,
        size: u64,
        manifest: Manifest,
        api: String,
        report: &Report,
        verdict: Verdict,
    ) {
        let (commit, time) = self.kernel_loaded().running();
        let named = |commit: &str, time: i64| match released(time) {
            Some(t) => format!("{}（{t}）", kernel::short(commit)),
            None => kernel::short(commit).to_string(),
        };
        let head = format!(
            "{} → {}，约 {}。",
            named(&commit, time),
            named(&manifest.upstream, manifest.time),
            crate::size(size as i64)
        );
        if report.blocked() {
            self.alert("无法更新内核", format!("{head}\n\n{}", report.text()));
            return;
        }
        *OFFER.locked() = Some(Pending {
            tag,
            manifest,
            api,
            size,
        });
        let (title, note) = match verdict {
            Verdict::Other => ("可切换内核", "无法确认它是否比当前内核新。\n"),
            _ => ("发现新内核", ""),
        };
        self.confirm_labeled(
            title,
            format!("{head}\n\n{note}{}", report.text()),
            "kernel-download",
            String::new(),
            ("更新", "取消", false),
        );
    }

    pub(crate) fn kernel_confirmed(self: &Arc<Self>, action: &str, yes: bool) {
        match (action, yes) {
            ("kernel-download", true) => self.download_kernel(),
            ("kernel-download", false) => {
                OFFER.locked().take();
            }
            ("kernel-cancel", true) => CANCEL.store(true, Ordering::SeqCst),
            ("kernel-restart", true) => self.restart_for_kernel(),
            ("kernel-restore", true) => {
                let dir = self.kernel_dir();
                let removed =
                    ["pending", "active"].iter().try_for_each(
                        |name| match std::fs::remove_dir_all(dir.join(name)) {
                            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                            _ => Ok(()),
                        },
                    );
                self.publish_settings();
                if let Err(e) = removed {
                    self.toast(format!("删除下载的内核失败：{e}"));
                } else if self.kernel_loaded().downloaded {
                    self.confirm_labeled(
                        "恢复自带内核",
                        "重启应用后改用应用自带的内核。".into(),
                        "kernel-restart",
                        String::new(),
                        ("立即重启", "稍后", false),
                    );
                } else {
                    self.toast("已删除下载的内核");
                }
            }
            _ => {}
        }
    }

    pub(crate) fn kernel_restore_tapped(self: &Arc<Self>) {
        self.confirm_labeled(
            "回退到自带内核",
            "删除下载的内核，改用应用自带的内核？".into(),
            "kernel-restore",
            String::new(),
            ("回退", "取消", true),
        );
    }

    fn download_kernel(self: &Arc<Self>) {
        let Some(size) = OFFER.locked().as_ref().map(|p| p.size) else {
            return;
        };
        CANCEL.store(false, Ordering::SeqCst);
        self.set_kernel_busy(Some(percent(0, size)));
        self.spawn(move |app| {
            let result = app.stage_kernel(size);
            let offer = OFFER.locked().take();
            app.set_kernel_busy(None);
            match (result, offer) {
                (Ok(()), _) if CANCEL.load(Ordering::SeqCst) => {
                    let _ = std::fs::remove_dir_all(app.kernel_dir().join("pending"));
                    app.publish_settings();
                }
                (Ok(()), Some(p)) => app.ask_kernel_restart(&p.manifest),
                (Err(e), _) if e == CANCELLED || CANCEL.load(Ordering::SeqCst) => {}
                (Err(e), _) => app.alert("内核下载失败", e),
                (Ok(()), None) => {}
            }
        });
    }

    /// Downloads into `staging`, checks the library against the manifest, then moves the
    /// whole directory to `pending` for KernelLoader.
    fn stage_kernel(self: &Arc<Self>, size: u64) -> Result<(), String> {
        let (tag, manifest_sha, api) = {
            let offer = OFFER.locked();
            let p = offer.as_ref().ok_or("没有要下载的内核")?;
            (
                p.tag.clone(),
                p.manifest.library_sha256.clone(),
                p.api.clone(),
            )
        };
        let dir = self.kernel_dir();
        let staging = dir.join("staging");
        let _ = std::fs::remove_dir_all(&staging);
        std::fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
        let library = staging.join("libconcord.so");
        let mut shown = 0u64;
        let step = (size / 50).max(1 << 18);
        download(&tag, &library, |received, total| {
            if received - shown >= step || received == total {
                shown = received;
                *BUSY.locked() = Some(percent(received, total.max(size)));
                self.publish_settings();
            }
        })
        .inspect_err(|_| {
            let _ = std::fs::remove_dir_all(&staging);
        })?;
        if CANCEL.load(Ordering::SeqCst) {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(CANCELLED.into());
        }
        let bytes = std::fs::read(&library).map_err(|e| e.to_string())?;
        if crate::update::hex(&crate::mitm::sha256(&bytes)) != manifest_sha {
            let _ = std::fs::remove_dir_all(&staging);
            return Err("内核文件校验失败，已删除".into());
        }
        let manifest = OFFER
            .locked()
            .as_ref()
            .map(|p| manifest_json(&p.manifest))
            .unwrap_or_default();
        std::fs::write(staging.join(kernel::MANIFEST), manifest).map_err(|e| e.to_string())?;
        std::fs::write(staging.join(kernel::API), api).map_err(|e| e.to_string())?;
        let pending = dir.join("pending");
        let _ = std::fs::remove_dir_all(&pending);
        std::fs::rename(&staging, &pending).map_err(|e| e.to_string())?;
        let _ = std::fs::remove_file(dir.join("fallback-shown"));
        Ok(())
    }

    fn ask_kernel_restart(self: &Arc<Self>, manifest: &Manifest) {
        let running = self.run_state.locked().as_str() == "STARTED";
        let text = format!(
            "内核 {} 已下载并校验。重启应用后切换到它{}",
            kernel::short(&manifest.upstream),
            if running {
                "，代理会先停止，重启后自动重新连接。"
            } else {
                "。"
            }
        );
        self.confirm_labeled(
            "内核已就绪",
            text,
            "kernel-restart",
            String::new(),
            ("立即重启", "稍后", false),
        );
    }

    fn restart_for_kernel(self: &Arc<Self>) {
        let resume = self.kernel_dir().join("resume");
        if self.run_state.locked().as_str() == "STARTED" {
            let _ = std::fs::write(&resume, b"1");
        }
        self.spawn(move |app| {
            if let Err(e) = app
                .core_shell_bridge()
                .and_then(|b| b.shell("app.restart", json!({}), Duration::from_secs(30)))
            {
                let _ = std::fs::remove_file(&resume);
                app.toast(format!("重启失败：{e}"));
            }
        });
    }

    /// Right after the shell answers, before the Core must: tell the user a downloaded kernel
    /// was set aside, drop one the APK no longer fits or has caught up with, and note a run
    /// the kernel restart stopped. A kernel that fails core.hello still gets dropped here.
    pub(crate) fn kernel_check_disk(self: &Arc<Self>) {
        let dir = self.kernel_dir();
        let loaded = self.kernel_loaded();
        if let Some(reason) = &loaded.fallback {
            let shown = dir.join("fallback-shown");
            if std::fs::read_to_string(&shown).ok().as_deref() != Some(reason.as_str()) {
                let _ = std::fs::write(&shown, reason);
                self.alert(
                    "已恢复自带内核",
                    "下载的内核未能正常启动，已改用应用自带的内核。",
                );
            }
        }
        let active = dir.join("active");
        if loaded.downloaded && active.join("libconcord.so").is_file() {
            let bundled = (kernel::BUNDLED_COMMIT, kernel::bundled_time());
            let superseded = loaded
                .manifest
                .as_ref()
                .is_some_and(|m| kernel::superseded(m, bundled));
            let unfit = std::fs::read_to_string(active.join(kernel::API))
                .ok()
                .and_then(|t| serde_json::from_str::<Value>(&t).ok())
                .is_none_or(|new| {
                    let old: Value = serde_json::from_str(kernel::BUNDLED_API).unwrap_or_default();
                    kernel::compare(&old, &new).blocked()
                });
            if unfit {
                let _ = std::fs::remove_dir_all(&active);
                self.confirm_labeled(
                    "内核需要更换",
                    "应用已更新，下载的内核与新版本不兼容，重启应用后改用自带的内核。".into(),
                    "kernel-restart",
                    String::new(),
                    ("立即重启", "稍后", false),
                );
            } else if superseded {
                let _ = std::fs::remove_dir_all(&active);
            }
        }
        if std::fs::remove_file(dir.join("resume")).is_ok() {
            RESUME.store(true, Ordering::SeqCst);
        }
    }

    pub(crate) fn kernel_resume_pending(&self) -> bool {
        RESUME.load(Ordering::SeqCst)
    }

    /// Once the Core answers: reconnect the run the kernel restart stopped.
    pub(crate) fn kernel_connected(self: &Arc<Self>) {
        if RESUME.swap(false, Ordering::SeqCst) {
            if self.run_state.locked().as_str() != "STARTED" {
                self.spawn(|app| {
                    if let Err(e) = app.start_vpn() {
                        app.toast(e);
                    }
                });
            }
        }
    }
}

fn manifest_json(m: &Manifest) -> String {
    let mut files = serde_json::Map::new();
    files.insert(kernel::LIBRARY.into(), json!(m.library_sha256));
    files.insert(kernel::API.into(), json!(m.api_sha256));
    json!({
        "upstream": m.upstream,
        "time": m.time,
        "protocol": m.protocol,
        "bundled": kernel::BUNDLED_COMMIT,
        "files": files,
    })
    .to_string()
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_kernel_shows_its_release_time_to_the_minute() {
        assert_eq!(super::released(0), None);
        let t = super::released(1_764_720_000).unwrap();
        assert_eq!((t.len(), &t[4..5], &t[13..14]), (16, "-", ":"));
    }
}
