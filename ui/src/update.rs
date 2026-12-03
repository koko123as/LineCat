//! Self update: which release file this build installs, the newest release of its line and
//! the checksum a download is verified against. FlClash: lib/common/app_update.dart,
//! lib/common/release_asset.dart, lib/common/release_version.dart (`newestOfAllReleases`).

use serde_json::Value;
use std::cmp::Ordering;

pub const REPOSITORY: &str = "koko123as/LineCat";
/// Releases up to v0.9.5-rs.3 name their files FlClash- and so are never offered.
const FILE_PREFIX: &str = "SeasonCat";

pub const STARTED: &str = "已开始下载更新，可在首页查看进度";
pub const READY: &str = "更新已下载，可在首页安装";
pub const FAILED: &str = "更新失败";
pub const DOWNLOAD_FAILED: &str = "无法下载更新。";
pub const NOT_VERIFIED: &str = "下载的更新未通过校验。";
pub const FILE_MISSING: &str = "未找到更新文件，请在发布页手动下载。";
pub const INSTALL_FAILED: &str = "无法安装更新，可以前往发布页手动下载。";
pub const GO_DOWNLOAD: &str = "前往下载";
pub const TEST: &str = "更新下载测试";
/// `browserUa`: the release requests and the system download name a browser, as FlClash.
pub const BROWSER_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
     (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36";

/// `selfUpdateAssetFor`: the APK's arch for this build, None where none is published.
pub fn self_update_arch() -> Option<&'static str> {
    if !cfg!(target_os = "android") {
        return None;
    }
    if cfg!(target_arch = "aarch64") {
        Some("arm64")
    } else if cfg!(target_arch = "arm") {
        Some("armv7")
    } else if cfg!(target_arch = "x86_64") {
        Some("amd64")
    } else {
        None
    }
}

/// `releaseVersionOfTag`: GitHub rewrites `+` in asset names.
pub fn version_of_tag(tag: &str) -> String {
    tag.strip_prefix('v').unwrap_or(tag).replace('+', ".")
}

fn is_file_version(v: &str) -> bool {
    let (core, pre) = match v.split_once('-') {
        Some((c, p)) => (c, Some(p)),
        None => (v, None),
    };
    let parts: Vec<&str> = core.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
        && pre.is_none_or(|p| {
            !p.is_empty() && p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.')
        })
}

pub fn names_release_files(tag: &str) -> bool {
    is_file_version(&version_of_tag(tag))
}

pub fn asset_name(tag: &str, arch: &str) -> String {
    format!("{FILE_PREFIX}-{}-android-{arch}.apk", version_of_tag(tag))
}

pub fn checksums_name(tag: &str) -> String {
    format!("{FILE_PREFIX}-{}-SHA256SUMS", version_of_tag(tag))
}

pub fn asset_url(tag: &str, name: &str) -> String {
    format!("https://github.com/{REPOSITORY}/releases/download/{tag}/{name}")
}

pub fn release_page(tag: &str) -> String {
    format!("https://github.com/{REPOSITORY}/releases/tag/{tag}")
}

/// `releaseChecksum`: `<sha256> <name>` or `<sha256> *<name>` lines.
pub fn checksum(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let line = line.trim();
        let (hash, rest) = line.split_at_checked(64)?;
        let file = rest
            .strip_prefix("  ")
            .or_else(|| rest.strip_prefix(" *"))
            .or_else(|| rest.strip_prefix(' '))?;
        (hash.bytes().all(|b| b.is_ascii_hexdigit()) && file == name).then(|| hash.to_lowercase())
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct Version {
    core: [u64; 3],
    pre: Vec<String>,
    build: u64,
}

impl Version {
    pub fn parse(tag: &str) -> Option<Self> {
        let t = tag.trim();
        let t = t.strip_prefix('v').unwrap_or(t);
        let (rest, build) = match t.split_once('+') {
            Some((r, b)) if !b.is_empty() && b.bytes().all(|c| c.is_ascii_digit()) => {
                (r, b.parse().ok()?)
            }
            Some(_) => return None,
            None => (t, 0),
        };
        let (core, pre) = match rest.split_once('-') {
            Some((c, p)) => (c, p.split('.').map(String::from).collect::<Vec<_>>()),
            None => (rest, Vec::new()),
        };
        if pre
            .iter()
            .any(|p| p.is_empty() || !p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
        {
            return None;
        }
        let nums: Vec<u64> = core
            .split('.')
            .map(|n| {
                (!n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
                    .then(|| n.parse().ok())
                    .flatten()
            })
            .collect::<Option<_>>()?;
        let core: [u64; 3] = nums.try_into().ok()?;
        Some(Version { core, pre, build })
    }

    /// The rs line names itself in its first prerelease identifier.
    pub fn is_rs(&self) -> bool {
        self.pre.first().is_some_and(|p| p == "rs")
    }

    fn precedence(&self, other: &Self) -> Ordering {
        self.core
            .cmp(&other.core)
            .then_with(|| match (self.pre.is_empty(), other.pre.is_empty()) {
                (true, true) => Ordering::Equal,
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                _ => {
                    for (a, b) in self.pre.iter().zip(&other.pre) {
                        let order = identifier(a, b);
                        if order != Ordering::Equal {
                            return order;
                        }
                    }
                    self.pre.len().cmp(&other.pre.len())
                }
            })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.precedence(other).then(self.build.cmp(&other.build)))
    }
}

fn identifier(a: &str, b: &str) -> Ordering {
    fn num(s: &str) -> Option<&str> {
        (!s.is_empty() && s.bytes().all(|c| c.is_ascii_digit())).then_some(s)
    }
    match (num(a), num(b)) {
        (Some(x), Some(y)) => {
            let (x, y) = (x.trim_start_matches('0'), y.trim_start_matches('0'));
            x.len().cmp(&y.len()).then_with(|| x.cmp(y))
        }
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        _ => a.cmp(b),
    }
}

/// `newestOfAllReleases` on one page of the release list: the newest rs tag that names
/// release files and carries its checksums.
pub fn newest_of(releases: &Value) -> Option<String> {
    let mut found: Vec<(Version, String)> = releases
        .as_array()?
        .iter()
        .filter(|r| r.get("draft").and_then(Value::as_bool) != Some(true))
        .filter_map(|r| {
            let tag = r.get("tag_name")?.as_str()?.to_string();
            let v = Version::parse(&tag).filter(Version::is_rs)?;
            let sums = checksums_name(&tag);
            let has_sums = r
                .get("assets")?
                .as_array()?
                .iter()
                .any(|a| a.get("name").and_then(Value::as_str) == Some(sums.as_str()));
            (has_sums && names_release_files(&tag)).then_some((v, tag))
        })
        .collect();
    found.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(Ordering::Equal));
    found.into_iter().next().map(|(_, tag)| tag)
}

/// `releaseTagsOfFeed`: the tags the release feed's entry links name.
pub fn release_tags_of_feed(feed: &str) -> Vec<String> {
    let mut tags = Vec::new();
    let mut rest = feed;
    while let Some(at) = rest.find("<link") {
        rest = &rest[at + 5..];
        let tag_end = rest.find('>').unwrap_or(rest.len());
        let attrs = &rest[..tag_end];
        let Some(h) = attrs.find("href=\"") else {
            continue;
        };
        let href = &attrs[h + 6..];
        let href = &href[..href.find('"').unwrap_or(href.len())];
        let path = href.split(['?', '#']).next().unwrap_or("");
        let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
        if let Some(i) = segments.iter().position(|s| *s == "tag") {
            if let Some(tag) = segments.get(i + 1) {
                tags.push(tag.to_string());
            }
        }
    }
    tags
}

/// `_candidates`: the rs tags that name release files, newest first.
pub fn feed_candidates(tags: &[String]) -> Vec<String> {
    let mut found: Vec<(Version, String)> = tags
        .iter()
        .filter(|t| names_release_files(t))
        .filter_map(|t| Some((Version::parse(t).filter(Version::is_rs)?, t.clone())))
        .collect();
    found.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(Ordering::Equal));
    found.dedup_by(|a, b| a.1 == b.1);
    found.into_iter().map(|(_, t)| t).collect()
}

const CHANGELOG_JSON: &str = "<!-- flclash:changelog:json";
const NOTES_BEGIN: &str = "<!-- flclash:changelog:begin -->";
const NOTES_END: &str = "<!-- flclash:changelog:end -->";

/// `parseReleaseChangelog` and `visibleGroups`: the first version's groups with their
/// titles (`changelogGroupTitle`), when the body carries schema 2's JSON.
pub fn changelog_groups(body: &str) -> Option<Vec<(&'static str, Vec<String>)>> {
    let start = body.find(CHANGELOG_JSON)? + CHANGELOG_JSON.len();
    let end = start + body[start..].find("-->")?;
    let json: Value = serde_json::from_str(&body[start..end]).ok()?;
    if json.get("schemaVersion").and_then(Value::as_i64) != Some(2) {
        return None;
    }
    let version = json.get("versions")?.as_array()?.first()?;
    let groups = version.get("groups").and_then(Value::as_array);
    Some(
        groups
            .into_iter()
            .flatten()
            .filter_map(|g| {
                let title = match g.get("type").and_then(Value::as_str)? {
                    "breaking" => "重大变更",
                    "feat" => "新功能",
                    "fix" => "问题修复",
                    "perf" => "性能优化",
                    "revert" => "已回滚",
                    _ => return None,
                };
                let entries: Vec<String> = g
                    .get("entries")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .map(|e| {
                        e.get("text")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string()
                    })
                    .collect();
                (!entries.is_empty()).then_some((title, entries))
            })
            .collect(),
    )
}

/// `parseReleaseBody`: the `- ` lines between the notes markers, else of the whole body.
pub fn release_body_items(body: &str) -> Vec<String> {
    let scoped = match body.find(NOTES_BEGIN) {
        Some(b) => {
            let rest = &body[b + NOTES_BEGIN.len()..];
            &rest[..rest.find(NOTES_END).unwrap_or(rest.len())]
        }
        None => body,
    };
    scoped
        .lines()
        .filter_map(|l| {
            let l = l.trim_start_matches([' ', '\t']);
            let rest = l.strip_prefix('-')?;
            rest.starts_with([' ', '\t'])
                .then(|| rest.trim().to_string())
                .filter(|t| !t.is_empty())
        })
        .collect()
}

/// `_releaseSpan`: the tag, then the changelog's groups under their titles, else the
/// body's list items.
pub fn release_text(tag: &str, body: &str) -> String {
    let mut text = format!("{tag}\n");
    match changelog_groups(body) {
        Some(groups) => {
            for (title, entries) in groups {
                text.push_str(&format!("\n{title}\n"));
                for e in entries {
                    text.push_str(&format!("• {e}\n"));
                }
            }
        }
        None => {
            let items = release_body_items(body);
            if !items.is_empty() {
                text.push('\n');
            }
            for i in items {
                text.push_str(&format!("- {i}\n"));
            }
        }
    }
    text.trim_end().to_string()
}

/// `checkUpdateResultHandle`'s question; an empty `no` keeps the dialog's own 取消.
#[derive(Debug, PartialEq)]
pub struct Offer {
    pub text: String,
    pub yes: &'static str,
    pub no: &'static str,
}

pub fn offer(tag: &str, notes: &str, installs: bool, by_user: bool) -> Offer {
    Offer {
        text: release_text(tag, notes),
        yes: if installs { "更新" } else { GO_DOWNLOAD },
        no: if by_user { "" } else { "不再提示" },
    }
}

#[derive(Debug, PartialEq)]
pub enum Failure {
    Cancelled,
    /// `ReleaseFileMissingException`: the release page is opened instead.
    Missing,
    NotVerified,
    Failed(String),
}

impl Failure {
    /// `userFacingErrorMessage` with the reason; None where no dialog is shown.
    pub fn message(&self) -> Option<String> {
        match self {
            Failure::Cancelled | Failure::Missing => None,
            Failure::NotVerified => Some(NOT_VERIFIED.to_string()),
            Failure::Failed(reason) if reason.is_empty() => Some(DOWNLOAD_FAILED.to_string()),
            Failure::Failed(reason) => Some(format!("{DOWNLOAD_FAILED}\n{reason}")),
        }
    }
}

const TIMEOUT: &str = "请求超时，请检查网络或代理后重试";
const HOST_LOOKUP: &str = "无法解析服务器地址，请确认链接正确且 DNS 可用";
const CONNECTION: &str = "无法连接到服务器，请检查网络连接或代理设置";
const TLS: &str = "安全连接失败，服务器证书可能无效，或连接被拦截";

/// `_httpStatusMessage`.
pub fn http_status_message(code: u16) -> String {
    match code {
        401 | 403 | 407 => format!("服务器拒绝访问（HTTP {code}），链接可能已过期或凭据有误"),
        404 | 410 => format!("该地址下没有内容（HTTP {code}），请确认链接是否正确"),
        429 => "请求过于频繁（HTTP 429），请稍后再试".to_string(),
        500..=599 => format!("服务器出现问题（HTTP {code}），请稍后再试"),
        _ => format!("服务器拒绝了请求（HTTP {code}）"),
    }
}

/// `networkErrorMessage` for a request the app makes itself.
pub fn network_message(error: &ureq::Error) -> String {
    use std::io::ErrorKind;
    match error {
        ureq::Error::StatusCode(code) => http_status_message(*code),
        ureq::Error::Timeout(_) => TIMEOUT.to_string(),
        ureq::Error::HostNotFound => HOST_LOOKUP.to_string(),
        ureq::Error::ConnectionFailed | ureq::Error::ConnectProxyFailed(_) => {
            CONNECTION.to_string()
        }
        ureq::Error::Tls(_) | ureq::Error::Rustls(_) | ureq::Error::Pem(_) => TLS.to_string(),
        ureq::Error::Io(e) => match e.kind() {
            ErrorKind::TimedOut | ErrorKind::WouldBlock => TIMEOUT.to_string(),
            ErrorKind::ConnectionRefused
            | ErrorKind::ConnectionReset
            | ErrorKind::ConnectionAborted
            | ErrorKind::NotConnected
            | ErrorKind::BrokenPipe
            | ErrorKind::UnexpectedEof
            | ErrorKind::NetworkUnreachable
            | ErrorKind::HostUnreachable => CONNECTION.to_string(),
            // rustls reports a failed handshake as invalid data.
            ErrorKind::InvalidData => TLS.to_string(),
            _ => format!("网络请求失败：{e}"),
        },
        other => format!("网络请求失败：{other}"),
    }
}

/// `queryDownload`: 8 succeeded, 16 failed with an HTTP status or `ERROR_*` as reason.
pub enum SystemDownload {
    Running,
    Done,
    Failed(Failure),
}

pub fn system_download(state: &Value) -> SystemDownload {
    match state.get("status").and_then(Value::as_i64) {
        Some(8) => SystemDownload::Done,
        Some(16) => match state.get("reason").and_then(Value::as_i64) {
            Some(404) => SystemDownload::Failed(Failure::Missing),
            reason => SystemDownload::Failed(Failure::Failed(system_download_reason(reason))),
        },
        Some(_) => SystemDownload::Running,
        None => SystemDownload::Failed(Failure::Failed("系统下载任务已不存在".into())),
    }
}

fn system_download_reason(reason: Option<i64>) -> String {
    let text = match reason {
        Some(code @ 400..=599) => return http_status_message(code as u16),
        Some(1000) => "系统下载出现未知错误（ERROR_UNKNOWN）",
        Some(1001) => "无法写入下载文件（ERROR_FILE_ERROR）",
        Some(1002) => "服务器返回了系统下载无法处理的状态（ERROR_UNHANDLED_HTTP_CODE）",
        Some(1004) => "下载时网络数据出错，连接可能被中断（ERROR_HTTP_DATA_ERROR）",
        Some(1005) => "重定向次数过多（ERROR_TOO_MANY_REDIRECTS）",
        Some(1006) => "存储空间不足（ERROR_INSUFFICIENT_SPACE）",
        Some(1007) => "找不到存储设备（ERROR_DEVICE_NOT_FOUND）",
        Some(1008) => "下载中断后无法继续（ERROR_CANNOT_RESUME）",
        Some(1009) => "下载文件已存在（ERROR_FILE_ALREADY_EXISTS）",
        Some(1010) => "下载被系统阻止（ERROR_BLOCKED）",
        Some(code) => return format!("系统下载失败（原因 {code}）"),
        None => "系统下载失败",
    };
    text.to_string()
}

pub fn hex(digest: &[u8]) -> String {
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// `packageInstallFailed`: neither `STATUS_SUCCESS` nor `STATUS_FAILURE_ABORTED`.
pub fn install_failed(status: i64) -> bool {
    status != 0 && status != 3
}

pub fn install_status(status: i64) -> String {
    let name = match status {
        1 => "STATUS_FAILURE",
        2 => "STATUS_FAILURE_BLOCKED",
        3 => "STATUS_FAILURE_ABORTED",
        4 => "STATUS_FAILURE_INVALID",
        5 => "STATUS_FAILURE_CONFLICT",
        6 => "STATUS_FAILURE_STORAGE",
        7 => "STATUS_FAILURE_INCOMPATIBLE",
        8 => "STATUS_FAILURE_TIMEOUT",
        -1 => "STATUS_PENDING_USER_ACTION",
        _ => return format!("PackageInstaller 状态 {status}"),
    };
    format!("PackageInstaller 状态 {status}（{name}）")
}

/// The step between progress reports: a percent, or a MiB while the size is unknown.
pub fn progress_step(total: u64) -> u64 {
    if total > 0 {
        (total / 100).max(1)
    } else {
        1 << 20
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn names_follow_the_tag() {
        assert_eq!(
            asset_name("v0.9.4-rs.1+2", "arm64"),
            "SeasonCat-0.9.4-rs.1.2-android-arm64.apk"
        );
        assert_eq!(checksums_name("v1.0.0"), "SeasonCat-1.0.0-SHA256SUMS");
        assert!(names_release_files("v1.2.0-rs.3"));
        assert!(!names_release_files("nightly"));
        assert!(!names_release_files("v1.2.0-beta-1"));
        let hash = "A".repeat(64);
        let sums = format!("{hash}  other.apk\n{hash} *SeasonCat-1.apk\n");
        assert_eq!(checksum(&sums, "SeasonCat-1.apk"), Some("a".repeat(64)));
        assert_eq!(checksum(&sums, "missing"), None);
    }

    #[test]
    fn versions_order_as_semver_with_rebuilds() {
        let v = |t: &str| Version::parse(t).unwrap();
        assert!(v("v1.0.0") > v("v1.0.0-rs.9"));
        assert!(v("v1.0.0-rs.10") > v("v1.0.0-rs.9"));
        assert!(v("v1.0.0-rs.3+1") > v("v1.0.0-rs.3"));
        assert!(v("v1.0.0-rs.4") > v("v1.0.0-rs.3+1"));
        assert!(v("v1.0.0-rs.a") > v("v1.0.0-rs.1"));
        assert!(Version::parse("v1.0").is_none());
        assert!(v("v1.0.0-rs.1").is_rs() && !v("v1.0.0-beta").is_rs());
    }

    #[test]
    fn newest_rs_release_with_checksums() {
        let rel = |tag: &str, sums: bool, draft: bool| {
            let assets = if sums {
                json!([{"name": checksums_name(tag)}])
            } else {
                json!([])
            };
            json!({"tag_name": tag, "draft": draft, "assets": assets})
        };
        let list = json!([
            rel("v0.9.5-rs.1", false, false),
            rel("v0.9.6-rs.1", true, true),
            rel("v0.9.4-rs.2", true, false),
            rel("v0.9.4", true, false),
            rel("v0.9.4-rs.1", true, false),
        ]);
        assert_eq!(newest_of(&list).as_deref(), Some("v0.9.4-rs.2"));
        let old_names = json!([{
            "tag_name": "v0.9.5-rs.3",
            "draft": false,
            "assets": [{"name": "FlClash-0.9.5-rs.3-SHA256SUMS"}]
        }]);
        assert_eq!(newest_of(&old_names), None);
        assert!(install_failed(1) && !install_failed(0) && !install_failed(3));
    }

    #[test]
    fn feed_tags_fall_back_newest_first() {
        let feed = r#"<feed><link type="text/html" rel="alternate" href="https://github.com/o/r/releases"/>
<entry><link rel="alternate" type="text/html" href="https://github.com/o/r/releases/tag/v0.9.5-rs.1"/></entry>
<entry><link rel="alternate" href="https://github.com/o/r/releases/tag/v0.9.6-rs.2"/></entry>
<entry><link href="https://github.com/o/r/releases/tag/nightly"/></entry>
<entry><link href="https://github.com/o/r/releases/tag/v0.9.7"/></entry></feed>"#;
        let tags = release_tags_of_feed(feed);
        assert_eq!(
            tags,
            vec!["v0.9.5-rs.1", "v0.9.6-rs.2", "nightly", "v0.9.7"]
        );
        assert_eq!(feed_candidates(&tags), vec!["v0.9.6-rs.2", "v0.9.5-rs.1"]);
    }

    #[test]
    fn release_notes_group_as_the_changelog() {
        let body = r#"intro
<!-- flclash:changelog:json {"schemaVersion":2,"versions":[{"version":"1","tag":"v1","groups":[
 {"type":"feat","entries":[{"id":"a","text":"Add A"},{"id":"b","text":"Add B"}]},
 {"type":"chore","entries":[{"id":"c","text":"skip"}]},
 {"type":"fix","entries":[]},
 {"type":"breaking","entries":[{"id":"d","text":"Drop D"}]}]}]} -->"#;
        assert_eq!(
            release_text("v1", body),
            "v1\n\n新功能\n• Add A\n• Add B\n\n重大变更\n• Drop D"
        );
        let old = body.replace("\"schemaVersion\":2", "\"schemaVersion\":1");
        assert_eq!(release_text("v1", &old), "v1");
        let plain = "x\n<!-- flclash:changelog:begin -->\n- one\n  - two \n-three\n<!-- flclash:changelog:end -->\n- out";
        assert_eq!(release_text("v2", plain), "v2\n\n- one\n- two");
        assert_eq!(release_body_items("- a\n- b"), vec!["a", "b"]);
    }

    #[test]
    fn system_downloads_end_on_success_or_failure() {
        let at = |v: Value| system_download(&v);
        assert!(matches!(at(json!({"status": 2})), SystemDownload::Running));
        assert!(matches!(at(json!({"status": 8})), SystemDownload::Done));
        assert!(matches!(
            at(json!({"status": 16, "reason": 404})),
            SystemDownload::Failed(Failure::Missing)
        ));
        let reason = |v: Value| match at(v) {
            SystemDownload::Failed(Failure::Failed(reason)) => reason,
            _ => panic!("not a failure"),
        };
        assert_eq!(
            reason(json!({"status": 16, "reason": 1006})),
            "存储空间不足（ERROR_INSUFFICIENT_SPACE）"
        );
        assert_eq!(
            reason(json!({"status": 16, "reason": 403})),
            http_status_message(403)
        );
        assert_eq!(
            reason(json!({"status": 16, "reason": 1003})),
            "系统下载失败（原因 1003）"
        );
        assert_eq!(reason(json!({})), "系统下载任务已不存在");
    }

    #[test]
    fn network_failures_read_as_flclash() {
        assert_eq!(
            http_status_message(403),
            "服务器拒绝访问（HTTP 403），链接可能已过期或凭据有误"
        );
        assert_eq!(
            http_status_message(410),
            "该地址下没有内容（HTTP 410），请确认链接是否正确"
        );
        assert_eq!(
            http_status_message(429),
            "请求过于频繁（HTTP 429），请稍后再试"
        );
        assert_eq!(
            http_status_message(502),
            "服务器出现问题（HTTP 502），请稍后再试"
        );
        assert_eq!(http_status_message(302), "服务器拒绝了请求（HTTP 302）");
        assert_eq!(network_message(&ureq::Error::HostNotFound), HOST_LOOKUP);
        assert_eq!(network_message(&ureq::Error::ConnectionFailed), CONNECTION);
        assert_eq!(
            network_message(&ureq::Error::Timeout(ureq::Timeout::Connect)),
            TIMEOUT
        );
        assert_eq!(
            network_message(&ureq::Error::StatusCode(404)),
            http_status_message(404)
        );
        let io = |kind| ureq::Error::Io(std::io::Error::new(kind, "x"));
        assert_eq!(
            network_message(&io(std::io::ErrorKind::ConnectionReset)),
            CONNECTION
        );
        assert_eq!(network_message(&io(std::io::ErrorKind::InvalidData)), TLS);
        assert_eq!(
            network_message(&io(std::io::ErrorKind::Other)),
            "网络请求失败：x"
        );
        assert_eq!(
            install_status(4),
            "PackageInstaller 状态 4（STATUS_FAILURE_INVALID）"
        );
        assert_eq!(install_status(42), "PackageInstaller 状态 42");
    }

    #[test]
    fn offer_and_failures_read_as_flclash() {
        let o = offer("v1.0.0-rs.1", "- notes ", true, false);
        assert_eq!(o.text, "v1.0.0-rs.1\n\n- notes");
        assert_eq!((o.yes, o.no), ("更新", "不再提示"));
        let o = offer("v1", "", false, true);
        assert_eq!((o.text.as_str(), o.yes, o.no), ("v1", GO_DOWNLOAD, ""));
        assert_eq!(
            Failure::NotVerified.message().as_deref(),
            Some(NOT_VERIFIED)
        );
        assert_eq!(
            Failure::Failed("x".into()).message().as_deref(),
            Some("无法下载更新。\nx")
        );
        assert_eq!(
            Failure::Failed(String::new()).message().as_deref(),
            Some(DOWNLOAD_FAILED)
        );
        assert_eq!(Failure::Cancelled.message(), None);
        assert_eq!(hex(&crate::mitm::sha256(b"")[..2]), "e3b0");
    }
}
