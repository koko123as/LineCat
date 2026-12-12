//! `LiveStatusButton` and its deck: what is happening now and still needs the user, in order
//! of importance. FlClash: lib/views/dashboard/widgets/live_status*.

use serde_json::Value;

/// `ConfigWarning`, the ones at level warning.
#[derive(Clone, Debug, PartialEq)]
pub struct Warning {
    pub path: String,
    pub message: String,
}

/// `warningsOf` then `.warnings`: the info level ones are dropped.
pub fn warnings_of(reply: &Value) -> Vec<Warning> {
    let list = reply.get("warnings").and_then(Value::as_array);
    list.into_iter()
        .flatten()
        .filter(|w| w.get("level").and_then(Value::as_str) == Some("warning"))
        .map(|w| {
            let text = |k: &str| w.get(k).and_then(Value::as_str).unwrap_or("").to_string();
            Warning {
                path: text("path"),
                message: text("message"),
            }
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
pub enum Core {
    Stopped,
    Starting,
    Running,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Core(Core),
    Downloading {
        tag: String,
        received: i64,
        total: i64,
    },
    Ready {
        tag: String,
    },
    Consent(Vec<String>),
    Warnings(Vec<Warning>),
    Tailnet(Tailnet),
}

/// `TailnetLiveStatus`: the tailnet's phase and what its card says of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Tailnet {
    pub phase: crate::tailscale::Phase,
    pub name: String,
    pub exit: String,
    pub error: String,
    /// Why the last sign-in request failed, while a login is still needed.
    pub login_error: String,
    /// `tailnetSignInProvider`: a sign-in was asked for and its link has not arrived.
    pub signing_in: bool,
    /// This device's first address in the tailnet.
    pub address: String,
    pub online: usize,
    pub total: usize,
}

impl Tailnet {
    /// `watchTailnetStatuses`: nothing while off or waiting for a start.
    pub fn shown(
        phase: crate::tailscale::Phase,
        status: Option<&crate::tailscale::Status>,
        signing_in: bool,
    ) -> Option<Tailnet> {
        use crate::tailscale::Phase;
        if matches!(phase, Phase::Off | Phase::Idle) {
            return None;
        }
        let s = status.cloned().unwrap_or_default();
        Some(Tailnet {
            phase,
            exit: s.exit_peer().map(|p| p.name.clone()).unwrap_or_default(),
            address: s
                .own
                .as_ref()
                .and_then(|p| p.address())
                .unwrap_or_default()
                .to_string(),
            online: s.online_count(),
            total: s.peers.len(),
            login_error: s.login_error().to_string(),
            signing_in: signing_in && phase == Phase::NeedsLogin,
            name: s.name,
            error: s.error,
        })
    }
}

/// What the statuses are read from.
#[derive(Clone, Debug, Default)]
pub struct Sources {
    pub core: Option<Core>,
    /// Whether the Core runs in its own process; on Android it runs in the app's.
    pub separate_core: bool,
    pub update: Option<Status>,
    pub consent: Vec<String>,
    pub warnings: Vec<Warning>,
    pub tailnet: Option<Tailnet>,
}

/// `watchLiveStatuses`.
pub fn statuses(s: &Sources) -> Vec<Status> {
    let mut out = Vec::new();
    match &s.core {
        Some(Core::Stopped) => out.push(Status::Core(Core::Stopped)),
        Some(Core::Starting) if s.separate_core => out.push(Status::Core(Core::Starting)),
        _ => {}
    }
    if let Some(u) = &s.update {
        out.push(u.clone());
    }
    if !s.consent.is_empty() {
        out.push(Status::Consent(s.consent.clone()));
    }
    if !s.warnings.is_empty() {
        out.push(Status::Warnings(s.warnings.clone()));
    }
    if let (Some(t), false) = (&s.tailnet, s.core == Some(Core::Stopped)) {
        out.push(Status::Tailnet(t.clone()));
    }
    if s.separate_core && s.core == Some(Core::Running) {
        out.push(Status::Core(Core::Running));
    }
    out
}

fn is_running(s: &Status) -> bool {
    *s == Status::Core(Core::Running)
}

/// Tones shared by the pill and the cards: 0 neutral, 1 error, 2 warning, 3 success,
/// 4 primary.
pub const NEUTRAL: i32 = 0;
pub const ERROR: i32 = 1;
pub const WARNING: i32 = 2;
pub const SUCCESS: i32 = 3;
pub const PRIMARY: i32 = 4;

/// `_LiveStatusPill`, or the check of a running core alone (`kind` "running").
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pill {
    pub kind: String,
    pub tone: i32,
    pub text: String,
    pub progress: f32,
    /// `pillBadgeOf`: the tailnet's phase as its card's hero marks it.
    pub badge: String,
}

fn kind(s: &Status) -> &'static str {
    match s {
        Status::Core(Core::Stopped) => "stopped",
        Status::Core(Core::Starting) => "starting",
        Status::Core(Core::Running) => "running",
        Status::Downloading { .. } => "downloading",
        Status::Ready { .. } => "ready",
        Status::Consent(_) => "consent",
        Status::Warnings(_) => "warnings",
        Status::Tailnet(_) => "tailnet",
    }
}

fn percent(received: i64, total: i64) -> Option<i64> {
    (total > 0).then(|| received * 100 / total)
}

/// None while nothing is happening.
pub fn pill(list: &[Status]) -> Option<Pill> {
    let top = list.first()?;
    if is_running(top) {
        return Some(Pill {
            kind: "running".into(),
            tone: SUCCESS,
            ..Pill::default()
        });
    }
    let count = list.iter().filter(|s| !is_running(s)).count();
    let tone = match top {
        Status::Core(Core::Stopped) => ERROR,
        Status::Warnings(_) | Status::Consent(_) => WARNING,
        Status::Ready { .. } => SUCCESS,
        Status::Tailnet(_) => PRIMARY,
        _ => NEUTRAL,
    };
    let (text, progress) = match top {
        Status::Ready { .. } => ("100%".to_string(), 1.0),
        Status::Downloading {
            received, total, ..
        } => match percent(*received, *total) {
            Some(p) => (format!("{p}%"), *received as f32 / *total as f32),
            None => (crate::size(*received), 0.0),
        },
        Status::Tailnet(_) => (String::new(), 0.0),
        _ if count > 1 => (count.to_string(), 0.0),
        Status::Warnings(w) => (w.len().to_string(), 0.0),
        _ => (String::new(), 0.0),
    };
    let badge = match top {
        Status::Tailnet(t) => phase_tag(t.phase).to_string(),
        _ => String::new(),
    };
    Some(Pill {
        kind: kind(top).into(),
        tone,
        text,
        progress,
        badge,
    })
}

/// One card: its hero's tint, the two lines, the action and the question an action
/// asks first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Card {
    pub kind: String,
    pub tint: i32,
    pub title: String,
    pub body: String,
    pub action: String,
    pub action_tone: i32,
    pub ask_title: String,
    pub ask_body: String,
    pub ask_label: String,
    /// The download's percent or size, the update's tag, the module names.
    pub big: String,
    pub tag: String,
    pub progress: f32,
    pub chips: Vec<String>,
    pub warnings: Vec<Warning>,
}

/// `_progressText`.
fn progress_text(received: i64, total: i64) -> String {
    if total <= 0 {
        crate::size(received)
    } else {
        format!("{} / {}", crate::size(received), crate::size(total))
    }
}

/// `_StatusCard`'s content. `reason` is why the Core stopped, when known.
pub fn card(s: &Status, reason: Option<&str>, installed: &str) -> Card {
    let base = Card {
        kind: kind(s).into(),
        ..Card::default()
    };
    match s {
        Status::Core(Core::Stopped) => Card {
            tint: ERROR,
            title: "核心已停止".into(),
            body: reason.unwrap_or("应用与核心的连接已断开").into(),
            action: "重启核心".into(),
            action_tone: ERROR,
            ..base
        },
        Status::Core(Core::Starting) => Card {
            tint: PRIMARY,
            title: "正在启动核心".into(),
            body: "正在连接核心".into(),
            ..base
        },
        Status::Core(Core::Running) => Card {
            tint: NEUTRAL,
            title: "核心运行中".into(),
            body: "应用已连接到核心".into(),
            action: "强制重启".into(),
            ask_title: "强制重启核心？".into(),
            ask_body: "进行中的连接会断开".into(),
            ask_label: "重启".into(),
            ..base
        },
        Status::Downloading {
            tag,
            received,
            total,
        } => Card {
            tint: PRIMARY,
            title: "正在下载更新".into(),
            body: progress_text(*received, *total),
            action: "取消".into(),
            ask_title: "要停止下载更新吗？".into(),
            ask_body: "已下载的部分会被删除".into(),
            ask_label: "停止".into(),
            big: match percent(*received, *total) {
                Some(p) => format!("{p}%"),
                None => crate::size(*received),
            },
            tag: tag.clone(),
            progress: if *total > 0 {
                *received as f32 / *total as f32
            } else {
                0.0
            },
            ..base
        },
        Status::Ready { tag } => Card {
            tint: SUCCESS,
            title: "更新已就绪".into(),
            body: "更新已下载，点击安装".into(),
            action: "安装更新".into(),
            action_tone: SUCCESS,
            chips: vec![
                installed.trim_start_matches('v').to_string(),
                tag.trim_start_matches('v').to_string(),
            ],
            ..base
        },
        Status::Consent(names) => {
            let mut chips: Vec<String> = names.iter().take(2).cloned().collect();
            if names.len() > 2 {
                chips.push(format!("+{}", names.len() - 2));
            }
            Card {
                tint: WARNING,
                title: "模块已关闭".into(),
                body: if names.len() == 1 {
                    format!("{} 的更新带来了你未同意过的脚本或网络改动", names[0])
                } else {
                    format!(
                        "{} 个模块的更新带来了你未同意过的脚本或网络改动",
                        names.len()
                    )
                },
                action: "查看".into(),
                action_tone: WARNING,
                chips,
                ..base
            }
        }
        Status::Warnings(items) => Card {
            tint: WARNING,
            title: "配置警告".into(),
            body: format!("加载配置时有 {} 条警告", items.len()),
            action: "查看全部".into(),
            warnings: items.clone(),
            ..base
        },
        Status::Tailnet(t) => tailnet_card(t, base),
    }
}

/// The mark `TailnetBadge` draws for a phase.
fn phase_tag(phase: crate::tailscale::Phase) -> &'static str {
    use crate::tailscale::Phase;
    match phase {
        Phase::Connected => "connected",
        Phase::NeedsLogin => "needsLogin",
        Phase::NeedsApproval => "needsApproval",
        Phase::Failed => "failed",
        Phase::Off | Phase::Idle | Phase::Connecting => "connecting",
    }
}

/// `TailnetLiveStatus.cardOf`.
fn tailnet_card(t: &Tailnet, base: Card) -> Card {
    use crate::tailscale::Phase;
    let body = match t.phase {
        // `TailscaleView`'s sign-in row: the request's error first, then the wait for its link.
        Phase::NeedsLogin if !t.login_error.is_empty() => t.login_error.clone(),
        Phase::NeedsLogin if t.signing_in => crate::tailscale::SIGN_IN_PENDING.to_string(),
        Phase::NeedsLogin => "在浏览器中完成登录后自动连接。".to_string(),
        Phase::NeedsApproval => "已登录，管理员批准此设备后自动连接。".to_string(),
        Phase::Connected => {
            let mut lines = Vec::new();
            if !t.name.is_empty() {
                lines.push(t.name.clone());
            }
            if !t.exit.is_empty() {
                lines.push(crate::tailscale::exit_node_named(&t.exit));
            }
            lines.join("\n")
        }
        Phase::Failed => t.error.clone(),
        Phase::Off | Phase::Idle | Phase::Connecting => {
            "正在向控制服务器获取网络信息。".to_string()
        }
    };
    let (action, action_tone) = match t.phase {
        Phase::NeedsLogin if t.signing_in => ("正在登录…", NEUTRAL),
        Phase::NeedsLogin => ("登录", WARNING),
        Phase::Connected => ("管理", NEUTRAL),
        Phase::Failed => ("查看", ERROR),
        _ => ("", NEUTRAL),
    };
    let chips = match t.phase {
        Phase::Connected => {
            let mut chips = Vec::new();
            if !t.address.is_empty() {
                chips.push(format!("本机 {}", t.address));
            }
            chips.push(format!("{}/{} 在线", t.online, t.total));
            chips
        }
        Phase::NeedsLogin => vec!["尚未登录".to_string()],
        Phase::NeedsApproval => vec![t.name.clone()],
        Phase::Failed => vec![t.error.clone()],
        Phase::Off | Phase::Idle | Phase::Connecting => vec!["控制服务器".to_string()],
    };
    let chips = chips.into_iter().filter(|c| !c.is_empty()).collect();
    let tag = phase_tag(t.phase);
    Card {
        tint: NEUTRAL,
        title: t.phase.title().into(),
        body,
        action: action.into(),
        action_tone,
        big: t.phase.label().into(),
        tag: tag.into(),
        chips,
        ..base
    }
}

/// `showLiveStatusPreview`: one card of every kind, for the developer page.
pub fn preview() -> Vec<Status> {
    const MB: i64 = 1024 * 1024;
    let w = |path: &str, message: &str| Warning {
        path: path.into(),
        message: message.into(),
    };
    vec![
        Status::Core(Core::Stopped),
        Status::Core(Core::Starting),
        Status::Ready {
            tag: "v9.9.9".into(),
        },
        Status::Downloading {
            tag: "v9.9.9".into(),
            received: 18 * MB,
            total: 43 * MB,
        },
        Status::Consent(vec!["Ads".into(), "Scripts".into()]),
        // `configWarningStatusPreviews`: warnings that still change behaviour (FlClash 64ab6b9).
        Status::Warnings(vec![
            w(
                "proxies[12]",
                "relay-1: proxy type 'easytier' is not supported by this core",
            ),
            w(
                "proxy-groups.Streaming",
                "every member is unsupported, connections through this group are refused",
            ),
            w(
                "rules[48]",
                "rule script [pick] not found, so the rule never matches",
            ),
            w(
                "tun.exclude-uid-range",
                "key is not supported by this core and is ignored, so the TUN captures other traffic than the profile says",
            ),
            w(
                "dns.nameserver[0]",
                "dns.nameserver[0] is ignored: easytier DNS is not supported by this core",
            ),
        ]),
    ]
    .into_iter()
    .chain(tailnet_previews().into_iter().map(Status::Tailnet))
    .chain([Status::Core(Core::Running)])
    .collect()
}

/// `tailnetStatusPreviews`: connected, connecting, sign-in, approval and failed.
fn tailnet_previews() -> Vec<Tailnet> {
    use crate::tailscale::Phase;
    let status = Tailnet {
        phase: Phase::Connected,
        name: "example.ts.net".into(),
        exit: "router".into(),
        error: "control server unreachable".into(),
        login_error: String::new(),
        signing_in: false,
        address: "100.101.2.3".into(),
        online: 2,
        total: 3,
    };
    let bare = |phase| Tailnet {
        phase,
        name: String::new(),
        exit: String::new(),
        error: String::new(),
        login_error: String::new(),
        signing_in: false,
        address: String::new(),
        online: 0,
        total: 0,
    };
    vec![
        status.clone(),
        bare(Phase::Connecting),
        bare(Phase::NeedsLogin),
        Tailnet {
            phase: Phase::NeedsApproval,
            ..status.clone()
        },
        Tailnet {
            phase: Phase::Failed,
            ..status
        },
    ]
}

/// `_TicksPainter`'s sixty ticks in a 132 box as two paths, the lit ones and the rest.
pub fn ticks(value: f32) -> (String, String) {
    let lit = (value.clamp(0.0, 1.0) * 60.0).round() as usize;
    let (mut on, mut off) = (String::new(), String::new());
    for i in 0..60 {
        let angle = i as f32 / 60.0 * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
        let outer = 62.0;
        let inner = outer - if i % 5 == 0 { 13.0 } else { 8.0 };
        let (s, c) = angle.sin_cos();
        let seg = format!(
            "M{:.1} {:.1}L{:.1} {:.1}",
            66.0 + c * outer,
            66.0 + s * outer,
            66.0 + c * inner,
            66.0 + s * inner
        );
        if i < lit {
            on.push_str(&seg);
        } else {
            off.push_str(&seg);
        }
    }
    (on, off)
}

/// The deck's front after a drag of `dy` (down brings the next card forward), past
/// `_flipDistance` or flung faster than `_flipVelocity`.
pub fn flip(front: usize, count: usize, dy: f32, velocity: f32) -> usize {
    if count < 2 {
        return 0;
    }
    if dy > 60.0 || velocity > 700.0 {
        (front + 1) % count
    } else if dy < -60.0 || velocity < -700.0 {
        (front + count - 1) % count
    } else {
        front
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_warning_level_items_count() {
        let w = warnings_of(&json!({"warnings": [
            {"level": "warning", "path": "a", "message": "x"},
            {"level": "info", "path": "b", "message": "y"}]}));
        assert_eq!(w.len(), 1);
        assert_eq!(w[0].path, "a");
        assert!(warnings_of(&json!({})).is_empty());
    }

    #[test]
    fn statuses_follow_the_importance_order() {
        let warn = vec![Warning {
            path: String::new(),
            message: "m".into(),
        }];
        let s = Sources {
            core: Some(Core::Stopped),
            warnings: warn.clone(),
            consent: vec!["Ads".into()],
            ..Default::default()
        };
        let l = statuses(&s);
        assert_eq!(
            l.iter().map(kind).collect::<Vec<_>>(),
            ["stopped", "consent", "warnings"]
        );
        let s = Sources {
            core: Some(Core::Running),
            ..Default::default()
        };
        assert!(statuses(&s).is_empty());
        let s = Sources {
            core: Some(Core::Starting),
            ..Default::default()
        };
        assert!(statuses(&s).is_empty());
        let s = Sources {
            core: Some(Core::Running),
            separate_core: true,
            warnings: warn,
            ..Default::default()
        };
        assert_eq!(kind(statuses(&s).last().unwrap()), "running");
        let tailnet = Tailnet::shown(crate::tailscale::Phase::NeedsLogin, None, false);
        let s = Sources {
            core: Some(Core::Running),
            tailnet: tailnet.clone(),
            ..Default::default()
        };
        assert_eq!(kind(&statuses(&s)[0]), "tailnet");
        let s = Sources {
            core: Some(Core::Stopped),
            tailnet,
            ..Default::default()
        };
        assert_eq!(statuses(&s).len(), 1);
        assert!(Tailnet::shown(crate::tailscale::Phase::Idle, None, false).is_none());
    }

    #[test]
    fn pill_counts_and_shows_progress() {
        assert_eq!(pill(&[]), None);
        let p = pill(&[Status::Core(Core::Running)]).unwrap();
        assert_eq!(p.kind, "running");
        let warn = Status::Warnings(vec![
            Warning {
                path: String::new(),
                message: "a".into(),
            };
            3
        ]);
        assert_eq!(pill(&[warn.clone()]).unwrap().text, "3");
        let both = [Status::Core(Core::Stopped), warn.clone()];
        let p = pill(&both).unwrap();
        assert_eq!((p.text.as_str(), p.tone), ("2", ERROR));
        let dl = Status::Downloading {
            tag: "v1".into(),
            received: 25,
            total: 100,
        };
        let p = pill(&[dl, warn]).unwrap();
        assert_eq!((p.text.as_str(), p.progress), ("25%", 0.25));
        let p = pill(&[Status::Core(Core::Stopped)]).unwrap();
        assert_eq!(p.text, "");
    }

    #[test]
    fn tailnet_card_shows_the_sign_in_wait_then_why_it_failed() {
        use crate::tailscale::Phase;
        let bare = Tailnet::shown(Phase::NeedsLogin, None, false).unwrap();
        let idle = card(&Status::Tailnet(bare.clone()), None, "");
        assert_eq!(idle.action, "登录");
        let waiting = Tailnet {
            signing_in: true,
            ..bare
        };
        let busy = card(&Status::Tailnet(waiting.clone()), None, "");
        assert_eq!(
            (busy.body.as_str(), busy.action.as_str()),
            (crate::tailscale::SIGN_IN_PENDING, "正在登录…")
        );
        let refused = Tailnet {
            login_error: "invalid key".into(),
            ..waiting
        };
        assert_eq!(
            card(&Status::Tailnet(refused), None, "").body,
            "invalid key"
        );
        // Only a login still needed waits on a link.
        assert!(
            !Tailnet::shown(Phase::Connected, None, true)
                .unwrap()
                .signing_in
        );
    }

    #[test]
    fn cards_read_as_flclash() {
        let c = card(&Status::Core(Core::Stopped), None, "1.0.0");
        assert_eq!(
            (c.body.as_str(), c.action_tone),
            ("应用与核心的连接已断开", ERROR)
        );
        let c = card(&Status::Core(Core::Stopped), Some("boom"), "1.0.0");
        assert_eq!(c.body, "boom");
        let c = card(
            &Status::Consent(vec!["A".into(), "B".into(), "C".into()]),
            None,
            "",
        );
        assert_eq!(c.chips, ["A", "B", "+1"]);
        assert!(c.body.starts_with("3 个模块"));
        let c = card(&Status::Ready { tag: "v2.0".into() }, None, "v1.0");
        assert_eq!(c.chips, ["1.0", "2.0"]);
        let c = card(&preview()[3], None, "");
        assert_eq!(
            (c.big.as_str(), c.body.as_str()),
            ("41%", "18.0 MB / 43.0 MB")
        );
        assert_eq!(preview().len(), 12);
        assert_eq!(kind(&preview()[11]), "running");
        let c = card(&preview()[6], None, "");
        assert_eq!(c.body, "example.ts.net\n出口节点：router");
        assert_eq!(c.action, "管理");
        assert_eq!(c.chips, ["本机 100.101.2.3", "2/3 在线"]);
        assert_eq!(c.tag, "connected");
        let c = card(&preview()[10], None, "");
        assert_eq!(
            (c.tag.as_str(), c.body.as_str()),
            ("failed", "control server unreachable")
        );
        let p = pill(&preview()[8..]).unwrap();
        assert_eq!(
            (p.kind.as_str(), p.badge.as_str(), p.text.as_str()),
            ("tailnet", "needsLogin", "")
        );
    }

    #[test]
    fn ticks_split_by_the_share() {
        let (on, off) = ticks(0.25);
        assert_eq!(on.matches('M').count(), 15);
        assert_eq!(off.matches('M').count(), 45);
        assert!(off.starts_with("M66.0 4.0") || on.starts_with("M66.0 4.0"));
        assert!(ticks(0.0).0.is_empty());
    }

    #[test]
    fn a_drag_flips_past_the_distance() {
        assert_eq!(flip(0, 3, 80.0, 0.0), 1);
        assert_eq!(flip(0, 3, -80.0, 0.0), 2);
        assert_eq!(flip(2, 3, 30.0, 0.0), 2);
        assert_eq!(flip(2, 3, 10.0, 900.0), 0);
        assert_eq!(flip(0, 1, 200.0, 0.0), 0);
    }
}
