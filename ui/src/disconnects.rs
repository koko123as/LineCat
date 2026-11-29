//! 工具 → 崩溃日志 → 断连记录: what a disconnect is judged from (the shell's signals and the
//! UI's own stops), the record kept for each under `files/disconnects`, and how it reads.

use crate::boot_guard::ExitReason;
use crate::crash_log::wall_time;
use serde_json::{json, Value};
use std::collections::VecDeque;

pub const KEEP: usize = 5;
/// How long a stop's cause waits for the run to go down; a toggle that started instead leaves
/// its cause behind.
pub const FRESH_MS: i64 = 30_000;
/// The log lines kept in memory and on disk while a run lasts.
pub const RING: usize = 400;
/// The log shown around a disconnect; the export keeps the whole run's.
pub const BEFORE_MS: i64 = 120_000;
pub const AFTER_MS: i64 = 5_000;
pub const MAX_LINES: usize = 300;

pub const NO_RECORDS: &str = "暂无断连记录";
pub const BACKGROUND_OFF: &str = "后台日志记录已关闭";

/// The levels of the marks the recorder puts in the log where taking it stopped and resumed
/// because 后台记录断连日志 is off.
pub const GAP_OFF: &str = "gap-off";
pub const GAP_ON: &str = "gap-on";

/// While a run lasts or just after it; in the background only with 后台记录断连日志 on.
pub fn capturing(run_or_after: bool, foreground: bool, background: bool) -> bool {
    run_or_after && (foreground || background)
}

#[derive(Clone, Debug, PartialEq)]
pub struct LogLine {
    pub time: i64,
    pub level: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Exit {
    pub reason: ExitReason,
    /// `ApplicationExitInfo.REASON_*` as the system gave it.
    pub code: i64,
    pub timestamp: i64,
    pub description: String,
    pub status: i64,
    pub importance: Option<i64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    pub at: i64,
    pub started_at: i64,
    pub cause: String,
    pub detail: String,
    pub vpn: Option<bool>,
    /// The time is the last log's, with no exit record to give it.
    pub approx: bool,
    /// When the log began to be taken, 0 when it never was during the run.
    pub logs_from: i64,
    /// The app was in the background with 后台记录断连日志 off when the run went down.
    pub background_off: bool,
    pub exit: Option<Exit>,
    pub logs: Vec<LogLine>,
}

impl Record {
    pub fn parse(v: &Value) -> Option<Record> {
        let text = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let exit = v.get("exit").and_then(Exit::parse);
        let logs = v
            .get("logs")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(LogLine::parse)
            .collect();
        Some(Record {
            at: v.get("at")?.as_i64()?,
            started_at: v.get("startedAt").and_then(Value::as_i64).unwrap_or(0),
            cause: text("cause"),
            detail: text("detail"),
            vpn: v.get("vpn").and_then(Value::as_bool),
            approx: v.get("approx").and_then(Value::as_bool) == Some(true),
            logs_from: v.get("logsFrom").and_then(Value::as_i64).unwrap_or(0),
            background_off: v.get("backgroundOff").and_then(Value::as_bool) == Some(true),
            exit,
            logs,
        })
    }

    pub fn to_json(&self) -> Value {
        let mut v = json!({
            "at": self.at,
            "startedAt": self.started_at,
            "cause": self.cause,
            "detail": self.detail,
            "approx": self.approx,
            "logsFrom": self.logs_from,
            "backgroundOff": self.background_off,
            "logs": self.logs.iter().map(LogLine::to_json).collect::<Vec<_>>(),
        });
        if let Some(vpn) = self.vpn {
            v["vpn"] = vpn.into();
        }
        if let Some(e) = &self.exit {
            v["exit"] = json!({
                "reason": e.code,
                "timestamp": e.timestamp,
                "description": e.description,
                "status": e.status,
                "importance": e.importance,
            });
        }
        v
    }
}

impl LogLine {
    /// A Core `log.watch` entry; the opening snapshot (an empty object) is none.
    pub fn parse(v: &Value) -> Option<LogLine> {
        Some(LogLine {
            time: v.get("time")?.as_i64()?,
            level: v.get("level").and_then(Value::as_str).unwrap_or("").into(),
            text: v.get("text")?.as_str()?.into(),
        })
    }

    pub fn to_json(&self) -> Value {
        json!({"time": self.time, "level": self.level, "text": self.text})
    }
}

/// The run's log, newest last, at most [RING] lines.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ring {
    lines: VecDeque<LogLine>,
}

impl Ring {
    pub fn push(&mut self, line: LogLine) {
        self.lines.push_back(line);
        while self.lines.len() > RING {
            self.lines.pop_front();
        }
    }

    pub fn since(&self, from: i64) -> Vec<LogLine> {
        self.lines
            .iter()
            .filter(|l| l.time >= from)
            .cloned()
            .collect()
    }

    pub fn to_json(&self) -> Value {
        Value::Array(self.lines.iter().map(LogLine::to_json).collect())
    }

    pub fn from_json(v: &Value) -> Ring {
        let mut ring = Ring::default();
        for line in v
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(LogLine::parse)
        {
            ring.push(line);
        }
        ring
    }
}

/// One of the shell's `ShellSignals`: a run state, or which control or event stopped a run.
#[derive(Clone, Debug, PartialEq)]
pub struct Signal {
    pub seq: i64,
    pub time: i64,
    pub kind: SignalKind,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SignalKind {
    State {
        state: String,
        started_at: i64,
        vpn: bool,
    },
    Cause {
        cause: String,
        detail: String,
    },
}

impl Signal {
    pub fn parse(v: &Value) -> Option<Signal> {
        let text = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let kind = match v.get("kind")?.as_str()? {
            "state" => SignalKind::State {
                state: text("value"),
                started_at: v.get("startedAt").and_then(Value::as_i64).unwrap_or(0),
                vpn: v.get("vpn").and_then(Value::as_bool) == Some(true),
            },
            "cause" => SignalKind::Cause {
                cause: text("value"),
                detail: text("detail"),
            },
            _ => return None,
        };
        Some(Signal {
            seq: v.get("seq")?.as_i64()?,
            time: v.get("time")?.as_i64()?,
            kind,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub started_at: i64,
    pub vpn: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ended {
    pub at: i64,
    pub run: Run,
    pub cause: String,
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Nothing,
    Started(Run),
    Ended(Ended),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Cause {
    cause: String,
    detail: String,
    at: i64,
}

/// Follows the run through the signals, each taken once by its sequence number: a run ends
/// when it leaves STARTED for STOPPED (a restart that comes back to STARTED does not), at the
/// moment it left, with the cause marked last before that.
#[derive(Debug, Default)]
pub struct Tracker {
    last_seq: i64,
    cause: Option<Cause>,
    run: Option<Run>,
    down: Option<(i64, Option<Cause>)>,
}

/// A lost service and a failed start follow from whatever stopped the run, so they never
/// replace a cause marked before them.
fn is_consequence(cause: &str) -> bool {
    matches!(cause, "service_lost" | "start_failed")
}

impl Tracker {
    pub fn running(&self) -> bool {
        self.run.is_some()
    }

    pub fn mark(&mut self, cause: &str, detail: &str, at: i64) {
        if is_consequence(cause) && self.fresh(at).is_some() {
            return;
        }
        self.cause = Some(Cause {
            cause: cause.into(),
            detail: detail.into(),
            at,
        });
    }

    fn fresh(&self, now: i64) -> Option<&Cause> {
        self.cause
            .as_ref()
            .filter(|c| (0..=FRESH_MS).contains(&(now - c.at)))
    }

    fn take(&mut self, now: i64) -> Option<Cause> {
        let fresh = self.fresh(now).cloned();
        self.cause = None;
        fresh
    }

    pub fn feed(&mut self, s: &Signal) -> Step {
        if s.seq <= self.last_seq {
            return Step::Nothing;
        }
        self.last_seq = s.seq;
        let (state, started_at, vpn) = match &s.kind {
            SignalKind::Cause { cause, detail } => {
                self.mark(cause, detail, s.time);
                return Step::Nothing;
            }
            SignalKind::State {
                state,
                started_at,
                vpn,
            } => (state.as_str(), *started_at, *vpn),
        };
        match state {
            "STARTED" => {
                self.down = None;
                if self.run.is_some() {
                    return Step::Nothing;
                }
                let run = Run {
                    started_at: if started_at > 0 { started_at } else { s.time },
                    vpn,
                };
                self.run = Some(run.clone());
                self.cause = None;
                Step::Started(run)
            }
            "STARTING" | "STOPPING" => {
                if self.run.is_some() && self.down.is_none() {
                    self.down = Some((s.time, self.take(s.time)));
                }
                Step::Nothing
            }
            "STOPPED" => {
                let Some(run) = self.run.take() else {
                    self.cause = None;
                    return Step::Nothing;
                };
                let (at, cause) = self.down.take().unwrap_or((s.time, None));
                let cause = cause.or_else(|| self.take(s.time));
                self.cause = None;
                let (cause, detail) = cause.map(|c| (c.cause, c.detail)).unwrap_or_default();
                Step::Ended(Ended {
                    at,
                    run,
                    cause,
                    detail,
                })
            }
            _ => Step::Nothing,
        }
    }
}

/// The record of a run that ended with its process: the marker it left, the log kept on disk
/// and, from API 30, the system's exit record of that process.
pub fn recovered(marker: &Value, ring: &Ring, exit: Option<Exit>, fallback_at: i64) -> Record {
    let started_at = marker.get("startedAt").and_then(Value::as_i64).unwrap_or(0);
    let logs = ring.since(started_at);
    let at = exit
        .as_ref()
        .map(|e| e.timestamp)
        .filter(|t| *t > 0)
        .or_else(|| logs.last().map(|l| l.time))
        .unwrap_or(fallback_at);
    Record {
        at,
        started_at,
        cause: "process_died".into(),
        detail: String::new(),
        vpn: marker.get("vpn").and_then(Value::as_bool),
        approx: exit.is_none(),
        logs_from: marker.get("logsFrom").and_then(Value::as_i64).unwrap_or(0),
        background_off: false,
        exit,
        logs,
    }
}

impl Exit {
    pub fn parse(v: &Value) -> Option<Exit> {
        let code = v.get("reason").and_then(Value::as_i64).unwrap_or(0);
        Some(Exit {
            reason: ExitReason::from_code(code),
            code,
            timestamp: v.get("timestamp")?.as_i64()?,
            description: v
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string(),
            status: v.get("status").and_then(Value::as_i64).unwrap_or(0),
            importance: v.get("importance").and_then(Value::as_i64),
        })
    }
}

/// `1795855565000.json` → its stamp; other files in the folder are not records.
pub fn stamp_of(file_name: &str) -> Option<i64> {
    let stem = file_name.strip_suffix(".json")?;
    if stem.is_empty() || !stem.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    stem.parse().ok()
}

/// The record files past the newest [KEEP].
pub fn to_prune(names: &[String]) -> Vec<String> {
    let mut stamped: Vec<(i64, &String)> = names
        .iter()
        .filter_map(|n| stamp_of(n).map(|s| (s, n)))
        .collect();
    stamped.sort_by(|a, b| b.0.cmp(&a.0));
    stamped
        .into_iter()
        .skip(KEEP)
        .map(|(_, n)| n.clone())
        .collect()
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Verdict {
    pub title: String,
    pub explain: String,
    pub clues: Vec<String>,
}

fn verdict_of(title: &str, explain: &str) -> Verdict {
    Verdict {
        title: title.into(),
        explain: explain.into(),
        clues: Vec::new(),
    }
}

fn signal_name(n: i64) -> String {
    match n {
        6 => "SIGABRT".into(),
        9 => "SIGKILL".into(),
        11 => "SIGSEGV".into(),
        15 => "SIGTERM".into(),
        n => format!("信号 {n}"),
    }
}

/// `ActivityManager.RunningAppProcessInfo`'s importance levels.
fn importance_label(n: i64) -> String {
    let name = match n {
        100 => "前台",
        125 => "前台服务",
        150 | 325 => "休眠中的前台",
        200 => "可见",
        230 => "可感知",
        300 => "后台服务",
        350 => "无法保存状态",
        400 => "后台缓存",
        1000 => "已不存在",
        _ => return format!("退出时进程优先级：{n}"),
    };
    format!("退出时进程优先级：{name}（{n}）")
}

fn exit_verdict(e: &Exit) -> Verdict {
    use ExitReason::*;
    let mut v = match e.reason {
        Crash => verdict_of(
            "进程崩溃",
            "应用在运行中崩溃（Java 异常），堆栈见「应用崩溃记录」。",
        ),
        CrashNative => verdict_of(
            "进程崩溃（原生）",
            "应用在运行中发生原生崩溃，堆栈如有记录见「应用崩溃记录」。",
        ),
        Anr => verdict_of(
            "应用无响应（ANR）被系统结束",
            "主线程长时间没有响应，系统结束了进程。",
        ),
        LowMemory => verdict_of(
            "进程被系统杀死（内存不足）",
            "系统内存不足，回收了本应用的进程。",
        ),
        Signaled => {
            let name = signal_name(e.status);
            Verdict {
                title: format!("进程被信号终止（{name}）"),
                explain: format!(
                    "进程收到 {name} 后退出。系统没有记录是谁发出的：系统的后台清理、省电管理或其他工具都可能发出。"
                ),
                clues: Vec::new(),
            }
        }
        ExcessiveResourceUsage => verdict_of(
            "进程被系统杀死（资源占用过多）",
            "系统认为进程在后台占用了过多资源，结束了进程。",
        ),
        Freezer => verdict_of("进程被系统冻结后结束", "进程在后台被冻结，随后被系统结束。"),
        UserRequested => verdict_of(
            "进程被用户操作结束",
            "在系统设置中强行停止应用，或从最近任务中移除等用户操作结束了进程。",
        ),
        UserStopped => verdict_of("进程被用户停止", "用户在系统的任务管理中停止了应用。"),
        PermissionChange => verdict_of(
            "权限变更导致进程结束",
            "应用的某项权限被更改，系统结束了进程。",
        ),
        DependencyDied => verdict_of(
            "依赖的进程退出导致进程结束",
            "本应用依赖的进程退出，系统一并结束了进程。",
        ),
        PackageStateChange => verdict_of(
            "应用状态变更导致进程结束",
            "应用被停用或组件状态被更改，系统结束了进程。",
        ),
        PackageUpdated => verdict_of("应用更新导致进程结束", "安装了新版本，系统结束了旧进程。"),
        InitializationFailure => verdict_of("进程初始化失败", "进程启动时初始化失败。"),
        ExitSelf => verdict_of("进程自行退出", "进程自己调用了退出。"),
        Other => verdict_of(
            "进程被系统结束（其他原因）",
            "系统给出的退出原因不在已知类别中。",
        ),
        Unknown => verdict_of("进程意外终止（未知）", "系统记录的退出原因为未知。"),
    };
    if !e.description.is_empty() {
        v.clues.push(format!("系统说明：{}", e.description));
    }
    if e.reason != Signaled && e.status != 0 {
        v.clues.push(format!("退出状态：{}", e.status));
    }
    if let Some(i) = e.importance {
        v.clues.push(importance_label(i));
    }
    v
}

/// The cause the shell's entry path marked, or the process's exit record when the run ended
/// with its process; what cannot be told apart reads 未知 with whatever there is to go on.
pub fn verdict(r: &Record) -> Verdict {
    let mut v = match r.cause.as_str() {
        "app" => verdict_of("用户手动停止（应用内）", "在 SeasonCat 界面中停止了运行。"),
        "tile" => verdict_of(
            "用户手动停止（快速设置磁贴）",
            "通过下拉快速设置中的磁贴停止了运行。",
        ),
        "notification" => verdict_of("用户手动停止（通知栏）", "通过通知栏的停止按钮停止了运行。"),
        "shortcut" => verdict_of(
            "用户手动停止（快捷方式）",
            "通过桌面快捷方式或快捷操作停止了运行。",
        ),
        "suspend" => verdict_of(
            "按需运行挂起",
            "连接到「排除SSIDs」中的 Wi-Fi，运行被挂起；离开该网络后会自动恢复。",
        ),
        "revoked" => verdict_of(
            "系统收回 VPN",
            "系统撤销了本应用的 VPN，常见于其他 VPN 应用启动，或在系统设置中断开了 VPN。",
        ),
        "service_lost" => verdict_of(
            "VPN 服务被系统销毁或绑定丢失",
            "后台服务与应用的连接意外断开，应用随即停止了运行。",
        ),
        "start_failed" => verdict_of(
            "内核启动/运行出错",
            "重新启动服务时失败（例如切换 VPN 与代理模式后未能启动）。",
        ),
        "process_died" => match &r.exit {
            Some(e) => exit_verdict(e),
            None => verdict_of(
                "进程意外终止（未知）",
                "运行中进程被终止，系统没有提供退出原因（Android 11 以下不记录）。",
            ),
        },
        _ => verdict_of("未知", "没有找到断开前的操作记录，无法确定原因。"),
    };
    if !r.detail.is_empty() {
        let label = match r.cause.as_str() {
            "start_failed" => "错误",
            "service_lost" => "系统回报",
            _ => "附加信息",
        };
        v.clues.push(format!("{label}：{}", r.detail));
    }
    if r.approx {
        v.clues
            .push("断开时间为估计值：取自断开前最后一条内核日志或运行记录。".into());
    }
    v
}

/// "1 小时 02 分 05 秒", "3 分 08 秒", "12 秒"; 未知 without a start.
pub fn run_time(started_at: i64, at: i64) -> String {
    if started_at <= 0 || at < started_at {
        return "未知".into();
    }
    let s = (at - started_at) / 1000;
    let (h, m, s) = (s / 3600, s % 3600 / 60, s % 60);
    match (h, m) {
        (0, 0) => format!("{s} 秒"),
        (0, m) => format!("{m} 分 {s:02} 秒"),
        (h, m) => format!("{h} 小时 {m:02} 分 {s:02} 秒"),
    }
}

pub fn mode_label(vpn: Option<bool>) -> &'static str {
    match vpn {
        Some(true) => "VPN",
        Some(false) => "仅代理",
        None => "未知",
    }
}

/// The lines from [BEFORE_MS] before the disconnect to [AFTER_MS] after it, at most
/// [MAX_LINES] of the latest; and how many of the run's other lines are left out.
pub fn window(logs: &[LogLine], at: i64) -> (Vec<&LogLine>, usize) {
    let start = at - BEFORE_MS;
    let inside: Vec<&LogLine> = logs
        .iter()
        .filter(|l| l.time >= start && l.time <= at + AFTER_MS)
        .collect();
    let skip = inside.len().saturating_sub(MAX_LINES);
    let mut shown: Vec<&LogLine> = inside.into_iter().skip(skip).collect();
    let standing = logs
        .iter()
        .filter(|l| l.time < start && (l.level == GAP_OFF || l.level == GAP_ON))
        .last();
    if let Some(off) = standing.filter(|l| l.level == GAP_OFF) {
        shown.insert(0, off);
    }
    let hidden = logs.len() - shown.len();
    (shown, hidden)
}

fn line_text(l: &LogLine, offset: &dyn Fn(i64) -> i64) -> String {
    let time = wall_time(l.time, offset(l.time));
    match l.level.as_str() {
        GAP_OFF => return format!("—— {} 起{BACKGROUND_OFF} ——", &time[11..]),
        GAP_ON => return format!("—— {} 回到前台，恢复记录 ——", &time[11..]),
        _ => {}
    }
    let level = if l.level.is_empty() {
        "-"
    } else {
        l.level.as_str()
    };
    format!("{} [{level}] {}", &time[11..], l.text.trim_end())
}

fn lines_text(lines: &[&LogLine], offset: &dyn Fn(i64) -> i64) -> String {
    lines
        .iter()
        .map(|l| line_text(l, offset))
        .collect::<Vec<_>>()
        .join("\n")
}

pub const NO_LOGS: &str = "这段时间没有内核日志。内核只记录当前日志等级及以上的内容。";
pub const NOT_CAPTURED: &str = "这次运行期间界面未曾打开，没有采集内核日志。";

/// When the log began later than the run (the UI opened mid-run), from when.
fn late_start(r: &Record, offset: &dyn Fn(i64) -> i64) -> Option<String> {
    (r.logs_from > r.started_at + 1000 && r.started_at > 0).then(|| {
        let t = wall_time(r.logs_from, offset(r.logs_from));
        format!("日志从 {} 开始采集", &t[11..])
    })
}

/// The page's log: the window around the disconnect, and the note under it.
pub fn log_view(r: &Record, offset: &dyn Fn(i64) -> i64) -> (String, String) {
    let mut notes: Vec<String> = late_start(r, offset).into_iter().collect();
    if r.background_off {
        notes.insert(0, format!("断开时应用在后台，{BACKGROUND_OFF}"));
    }
    if r.logs_from == 0 && r.logs.is_empty() {
        let text = if r.background_off {
            BACKGROUND_OFF
        } else {
            NOT_CAPTURED
        };
        return (text.into(), notes.join("；"));
    }
    let (shown, hidden) = window(&r.logs, r.at);
    if shown.is_empty() {
        let text = if r.background_off {
            BACKGROUND_OFF
        } else {
            NO_LOGS
        };
        return (text.into(), notes.join("；"));
    }
    notes.push(if hidden > 0 {
        format!("显示断开前 2 分钟至断开后 5 秒的日志；本次运行的其余 {hidden} 行在导出的文件中")
    } else {
        "显示断开前 2 分钟至断开后 5 秒的日志".into()
    });
    (lines_text(&shown, offset), notes.join("；"))
}

/// The list row's subtitle: when, and how long the run had lasted.
pub fn row_subtitle(r: &Record, offset: &dyn Fn(i64) -> i64) -> String {
    format!(
        "{} · 运行 {}",
        wall_time(r.at, offset(r.at)),
        run_time(r.started_at, r.at)
    )
}

/// What 复制 and 导出 hand over: the record and the run's whole log.
pub fn export_text(r: &Record, offset: &dyn Fn(i64) -> i64) -> String {
    let v = verdict(r);
    let mut out = String::from("SeasonCat 断连记录\n");
    let approx = if r.approx { "（估计）" } else { "" };
    out.push_str(&format!(
        "断开时间：{}{approx}\n",
        wall_time(r.at, offset(r.at))
    ));
    out.push_str(&format!("运行时长：{}\n", run_time(r.started_at, r.at)));
    out.push_str(&format!("运行模式：{}\n", mode_label(r.vpn)));
    out.push_str(&format!("原因：{}\n说明：{}\n", v.title, v.explain));
    if !v.clues.is_empty() {
        out.push_str("线索：\n");
        for c in &v.clues {
            out.push_str(&format!("- {c}\n"));
        }
    }
    out.push_str("\n内核日志（本次运行）：\n");
    if let Some(late) = late_start(r, offset) {
        out.push_str(&format!("（{late}）\n"));
    }
    if r.background_off {
        out.push_str(&format!("（断开时应用在后台，{BACKGROUND_OFF}）\n"));
    }
    if r.logs_from == 0 && r.logs.is_empty() {
        out.push_str(if r.background_off {
            BACKGROUND_OFF
        } else {
            NOT_CAPTURED
        });
    } else if r.logs.is_empty() {
        out.push_str(NO_LOGS);
    } else {
        let all: Vec<&LogLine> = r.logs.iter().collect();
        out.push_str(&lines_text(&all, offset));
    }
    out.push('\n');
    out
}

/// `SeasonCat-disconnect-20261129-155500.txt`, by the local time of the disconnect.
pub fn file_name(r: &Record, offset: &dyn Fn(i64) -> i64) -> String {
    let t = wall_time(r.at, offset(r.at));
    let digits: String = t.chars().filter(char::is_ascii_digit).collect();
    format!("SeasonCat-disconnect-{}-{}.txt", &digits[..8], &digits[8..])
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const AT: i64 = 1_795_855_565_000;

    fn utc(_: i64) -> i64 {
        0
    }

    fn record(cause: &str) -> Record {
        Record {
            at: AT,
            started_at: AT - 3_725_000,
            cause: cause.into(),
            detail: String::new(),
            vpn: Some(true),
            approx: false,
            logs_from: AT - 3_725_000,
            background_off: false,
            exit: None,
            logs: Vec::new(),
        }
    }

    fn line(time: i64, text: &str) -> LogLine {
        LogLine {
            time,
            level: "error".into(),
            text: text.into(),
        }
    }

    #[test]
    fn a_record_reads_as_the_shell_writes_it() {
        let v = json!({
            "at": AT, "startedAt": AT - 1000, "cause": "process_died", "detail": "",
            "vpn": false,
            "exit": {"reason": 3, "timestamp": AT, "description": " lmk ", "status": 0, "importance": 125},
            "logs": [{"level": "error", "time": AT - 10, "text": "dial failed"}, {"time": 1}]
        });
        let r = Record::parse(&v).unwrap();
        assert_eq!(r.vpn, Some(false));
        assert_eq!(r.exit.as_ref().unwrap().reason, ExitReason::LowMemory);
        assert_eq!(r.exit.as_ref().unwrap().description, "lmk");
        assert_eq!(r.logs, vec![line(AT - 10, "dial failed")]);
        assert!(!r.approx);
        assert_eq!(Record::parse(&json!({"cause": "x"})), None);
    }

    #[test]
    fn only_the_newest_five_are_kept() {
        let mut names: Vec<String> = (1..=7).map(|i| format!("{i}000.json")).collect();
        names.push("ring.json".into());
        names.push("run.json".into());
        names.push("3000.json.tmp".into());
        let pruned = to_prune(&names);
        assert_eq!(
            pruned,
            vec!["2000.json".to_string(), "1000.json".to_string()]
        );
        assert!(to_prune(&names[..5]).is_empty());
        assert_eq!(stamp_of("12.json"), Some(12));
        assert_eq!(stamp_of(".json"), None);
        assert_eq!(stamp_of("-1.json"), None);
    }

    #[test]
    fn each_entry_path_has_its_own_cause() {
        let titles: Vec<String> = [
            "app",
            "tile",
            "notification",
            "shortcut",
            "suspend",
            "revoked",
            "service_lost",
            "start_failed",
        ]
        .iter()
        .map(|c| verdict(&record(c)).title)
        .collect();
        assert_eq!(titles[0], "用户手动停止（应用内）");
        assert!(titles[1].contains("磁贴"));
        assert!(titles[2].contains("通知栏"));
        assert!(titles[3].contains("快捷方式"));
        assert_eq!(titles[5], "系统收回 VPN");
        assert!(titles[6].contains("服务"));
        assert!(titles[7].contains("内核"));
        let mut unique = titles.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), titles.len());
        assert!(titles.iter().all(|t| !t.is_ascii()));
    }

    #[test]
    fn an_unmarked_disconnect_is_unknown_with_its_clues() {
        let v = verdict(&record(""));
        assert_eq!(v.title, "未知");
        let mut r = record("service_lost");
        r.detail = "Service binding died".into();
        assert_eq!(verdict(&r).clues, vec!["系统回报：Service binding died"]);
        let mut r = record("start_failed");
        r.detail = "tun.start failed".into();
        assert_eq!(verdict(&r).clues, vec!["错误：tun.start failed"]);
    }

    #[test]
    fn a_dead_process_is_judged_by_its_exit() {
        let mut r = record("process_died");
        assert!(verdict(&r).title.contains("未知"));
        r.approx = true;
        assert!(verdict(&r).clues.iter().any(|c| c.contains("估计")));
        let exit = |reason, status| Exit {
            reason,
            code: 0,
            timestamp: AT,
            description: String::new(),
            status,
            importance: Some(125),
        };
        r.approx = false;
        r.exit = Some(exit(ExitReason::LowMemory, 0));
        let v = verdict(&r);
        assert_eq!(v.title, "进程被系统杀死（内存不足）");
        assert_eq!(v.clues, vec!["退出时进程优先级：前台服务（125）"]);
        r.exit = Some(exit(ExitReason::Signaled, 9));
        assert_eq!(verdict(&r).title, "进程被信号终止（SIGKILL）");
        r.exit = Some(exit(ExitReason::Crash, 0));
        assert_eq!(verdict(&r).title, "进程崩溃");
        r.exit = Some(exit(ExitReason::CrashNative, 0));
        assert!(verdict(&r).title.contains("原生"));
        r.exit = Some(Exit {
            description: "excessive cpu".into(),
            importance: Some(400),
            ..exit(ExitReason::ExcessiveResourceUsage, 1)
        });
        assert_eq!(
            verdict(&r).clues,
            vec![
                "系统说明：excessive cpu",
                "退出状态：1",
                "退出时进程优先级：后台缓存（400）"
            ]
        );
        for code in 0..=17 {
            r.exit = Some(exit(ExitReason::from_code(code), 0));
            assert!(!verdict(&r).title.is_ascii(), "{code}");
        }
    }

    #[test]
    fn run_time_reads_in_units() {
        assert_eq!(run_time(AT - 12_000, AT), "12 秒");
        assert_eq!(run_time(AT - 188_000, AT), "3 分 08 秒");
        assert_eq!(run_time(AT - 3_725_000, AT), "1 小时 02 分 05 秒");
        assert_eq!(run_time(0, AT), "未知");
        assert_eq!(run_time(AT + 1, AT), "未知");
    }

    #[test]
    fn the_log_shows_the_window_around_the_disconnect() {
        let mut r = record("revoked");
        r.logs = vec![
            line(AT - BEFORE_MS - 1, "too early"),
            line(AT - BEFORE_MS, "first"),
            line(AT, "at"),
            line(AT + AFTER_MS, "last"),
            line(AT + AFTER_MS + 1, "too late"),
        ];
        let (shown, hidden) = window(&r.logs, r.at);
        let texts: Vec<&str> = shown.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, ["first", "at", "last"]);
        assert_eq!(hidden, 2);
        let (text, note) = log_view(&r, &utc);
        assert_eq!(text.lines().nth(1), Some("08:46:05 [error] at"));
        assert!(note.contains('2'));

        r.logs = (0..MAX_LINES as i64 + 3)
            .map(|i| line(AT - 1000 + i, &i.to_string()))
            .collect();
        let (shown, hidden) = window(&r.logs, r.at);
        assert_eq!(shown.len(), MAX_LINES);
        assert_eq!(shown[0].text, "3");
        assert_eq!(hidden, 3);

        r.logs.clear();
        assert_eq!(log_view(&r, &utc), (NO_LOGS.to_string(), String::new()));
        r.logs_from = 0;
        assert_eq!(log_view(&r, &utc).0, NOT_CAPTURED);
        r.logs_from = AT - 60_000;
        assert_eq!(log_view(&r, &utc).1, "日志从 08:45:05 开始采集");
    }

    fn signal(seq: i64, time: i64, kind: SignalKind) -> Signal {
        Signal { seq, time, kind }
    }

    fn state(seq: i64, time: i64, s: &str) -> Signal {
        signal(
            seq,
            time,
            SignalKind::State {
                state: s.into(),
                started_at: if s == "STARTED" { 100 } else { 0 },
                vpn: true,
            },
        )
    }

    fn cause(seq: i64, time: i64, c: &str) -> Signal {
        signal(
            seq,
            time,
            SignalKind::Cause {
                cause: c.into(),
                detail: String::new(),
            },
        )
    }

    #[test]
    fn signals_read_as_the_shell_sends_them() {
        let s = Signal::parse(
            &json!({"seq": 3, "time": 9, "kind": "state", "value": "STARTED", "startedAt": 5, "vpn": true}),
        );
        assert_eq!(
            s,
            Some(signal(
                3,
                9,
                SignalKind::State {
                    state: "STARTED".into(),
                    started_at: 5,
                    vpn: true
                }
            ))
        );
        let c = Signal::parse(
            &json!({"seq": 4, "time": 9, "kind": "cause", "value": "tile", "detail": ""}),
        );
        assert_eq!(c, Some(cause(4, 9, "tile")));
        assert_eq!(
            Signal::parse(&json!({"seq": 1, "time": 1, "kind": "other"})),
            None
        );
    }

    #[test]
    fn a_run_ends_when_it_stops_with_the_cause_marked_before() {
        let mut t = Tracker::default();
        assert_eq!(
            t.feed(&state(1, 100, "STARTED")),
            Step::Started(Run {
                started_at: 100,
                vpn: true
            })
        );
        assert_eq!(t.feed(&cause(2, 1_000, "tile")), Step::Nothing);
        assert_eq!(t.feed(&state(3, 1_010, "STOPPING")), Step::Nothing);
        let Step::Ended(e) = t.feed(&state(4, 1_500, "STOPPED")) else {
            panic!()
        };
        assert_eq!(
            (e.at, e.cause.as_str(), e.run.started_at),
            (1_010, "tile", 100)
        );
        assert!(!t.running());
        assert_eq!(t.feed(&state(4, 1_600, "STARTED")), Step::Nothing);
    }

    #[test]
    fn a_restart_is_not_a_disconnect() {
        let mut t = Tracker::default();
        t.feed(&state(1, 100, "STARTED"));
        t.feed(&state(2, 200, "STARTING"));
        assert_eq!(t.feed(&state(3, 300, "STARTED")), Step::Nothing);
        assert!(t.running());
        t.mark("service_lost", "Service binding died", 400);
        let Step::Ended(e) = t.feed(&state(4, 410, "STOPPED")) else {
            panic!()
        };
        assert_eq!(
            (e.at, e.cause.as_str(), e.detail.as_str()),
            (410, "service_lost", "Service binding died")
        );
    }

    #[test]
    fn a_consequence_keeps_the_cause_and_a_stale_cause_is_dropped() {
        let mut t = Tracker::default();
        t.feed(&state(1, 100, "STARTED"));
        t.feed(&cause(2, 1_000, "revoked"));
        t.feed(&cause(3, 1_001, "service_lost"));
        let Step::Ended(e) = t.feed(&state(4, 1_002, "STOPPED")) else {
            panic!()
        };
        assert_eq!(e.cause, "revoked");

        t.feed(&state(5, 2_000, "STARTED"));
        t.mark("app", "", 3_000);
        let Step::Ended(e) = t.feed(&state(6, 3_000 + FRESH_MS + 1, "STOPPED")) else {
            panic!()
        };
        assert_eq!(e.cause, "");

        t.feed(&cause(7, 9_000, "tile"));
        t.feed(&state(8, 9_001, "STOPPED"));
        t.feed(&state(9, 9_002, "STARTED"));
        let Step::Ended(e) = t.feed(&state(10, 9_003, "STOPPED")) else {
            panic!()
        };
        assert_eq!(e.cause, "", "a cause of a start that failed is not kept");
    }

    #[test]
    fn the_log_is_taken_in_the_background_only_when_switched_on() {
        assert!(capturing(true, true, false));
        assert!(capturing(true, false, true));
        assert!(!capturing(true, false, false));
        assert!(!capturing(false, true, true));
    }

    fn gap(time: i64, level: &str) -> LogLine {
        LogLine {
            time,
            level: level.into(),
            text: String::new(),
        }
    }

    #[test]
    fn a_background_without_logging_reads_as_such() {
        let mut r = record("revoked");
        r.logs = vec![
            line(AT - BEFORE_MS - 5_000, "before"),
            gap(AT - BEFORE_MS - 1_000, GAP_OFF),
        ];
        r.background_off = true;
        let (text, note) = log_view(&r, &utc);
        assert_eq!(text, "—— 08:44:04 起后台日志记录已关闭 ——");
        assert!(note.starts_with("断开时应用在后台，后台日志记录已关闭"));

        r.logs.push(gap(AT - 10_000, GAP_ON));
        r.logs.push(line(AT, "back"));
        r.background_off = false;
        let (text, _) = log_view(&r, &utc);
        assert_eq!(
            text,
            "—— 08:44:04 起后台日志记录已关闭 ——\n—— 08:45:55 回到前台，恢复记录 ——\n08:46:05 [error] back"
        );

        r.logs = vec![line(AT - BEFORE_MS - 1, "old")];
        r.logs_from = AT - 3_725_000;
        r.background_off = true;
        assert_eq!(log_view(&r, &utc).0, BACKGROUND_OFF);
        r.logs.clear();
        r.logs_from = 0;
        assert_eq!(log_view(&r, &utc).0, BACKGROUND_OFF);
        assert!(export_text(&r, &utc).contains("后台日志记录已关闭"));
    }

    #[test]
    fn the_ring_keeps_the_newest_lines() {
        let mut ring = Ring::default();
        for i in 0..RING as i64 + 5 {
            ring.push(line(i, "x"));
        }
        assert_eq!(ring.since(0).len(), RING);
        assert_eq!(ring.since(0)[0].time, 5);
        assert_eq!(ring.since(RING as i64).len(), 5);
        assert_eq!(Ring::from_json(&ring.to_json()), ring);
    }

    #[test]
    fn a_dead_process_is_recovered_from_its_marker() {
        let mut ring = Ring::default();
        ring.push(line(50, "old run"));
        ring.push(line(150, "this run"));
        let marker = json!({"startedAt": 100, "vpn": true, "pid": 7, "logsFrom": 100});
        let r = recovered(&marker, &ring, None, 999);
        assert_eq!(
            (r.at, r.approx, r.cause.as_str()),
            (150, true, "process_died")
        );
        assert_eq!(r.logs.len(), 1);
        let exit =
            Exit::parse(&json!({"reason": 3, "timestamp": 170, "status": 0, "importance": 125}));
        let r = recovered(&marker, &ring, exit, 999);
        assert_eq!((r.at, r.approx), (170, false));
        assert_eq!(r.exit.as_ref().unwrap().reason, ExitReason::LowMemory);
        assert_eq!(Record::parse(&r.to_json()), Some(r.clone()));
        let empty = recovered(&json!({}), &Ring::default(), None, 999);
        assert_eq!((empty.at, empty.logs_from), (999, 0));
    }

    #[test]
    fn the_export_carries_the_record_and_the_whole_log() {
        let mut r = record("revoked");
        r.logs = vec![line(AT - BEFORE_MS - 1, "early"), line(AT, "late")];
        let text = export_text(&r, &|_| 8 * 3600);
        assert!(text.contains("断开时间：2026-11-28 16:46:05\n"));
        assert!(text.contains("运行时长：1 小时 02 分 05 秒\n"));
        assert!(text.contains("运行模式：VPN\n"));
        assert!(text.contains("原因：系统收回 VPN\n"));
        assert!(text.contains("early") && text.contains("16:46:05 [error] late"));
        assert_eq!(
            file_name(&r, &|_| 8 * 3600),
            "SeasonCat-disconnect-20261128-164605.txt"
        );
        assert_eq!(
            row_subtitle(&r, &utc),
            "2026-11-28 08:46:05 · 运行 1 小时 02 分 05 秒"
        );
        r.approx = true;
        assert!(export_text(&r, &utc).contains("（估计）"));
    }
}
