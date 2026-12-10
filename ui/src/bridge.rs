//! The local socket to the Kotlin shell (`UiBridge.kt`).
//!
//! Every frame is `u32` big-endian payload length, one channel byte, then the payload.
//! Channel 0 carries the Core's JSON-RPC 2.0 messages verbatim; the shell forwards them to a
//! Core session it opened for this connection. Channel 1 carries small JSON shell commands
//! (`{"id":1,"op":"vpn.start",...}`), their answers (`{"id":1,"ok":true,...}`) and pushed
//! events (`{"ev":"state","state":"STARTED"}`).

use crate::panics::LockExt;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

pub const CH_CORE: u8 = 0;
pub const CH_SHELL: u8 = 1;
const MAX_FRAME: usize = 64 << 20;
const INITIAL_CREDIT: u64 = 4;
/// FlClash: lib/core/api/core_client.dart (`_resyncPause`).
const RESYNC_PAUSE: Duration = Duration::from_millis(50);

#[cfg(any(target_os = "android", target_os = "linux"))]
type Stream = std::os::unix::net::UnixStream;

pub type Handler = Box<dyn Fn(Value) + Send + Sync>;
pub type Resynced = Box<dyn Fn() + Send + Sync>;
/// `WatchFrame.dropped`: what the Core's queue left out of a frame.
pub type Dropped = Box<dyn Fn(u64) + Send + Sync>;
/// Dart's `onError`/`onDone`: the Core refused the stream or the link under it closed.
pub type Ended = Box<dyn Fn() + Send + Sync>;
/// A subscription as [`Bridge::unwatch`] names it; it outlives the reopens a resync makes.
pub type WatchId = u64;

/// A stream method: the handler gets the snapshot and then every event of the stream. The
/// Core ends a subscription that fell behind with a resync, after which it is opened again
/// and `resynced` hears that events were lost.
#[derive(Clone)]
struct Watch {
    key: WatchId,
    method: String,
    params: Value,
    handler: Arc<Handler>,
    resynced: Option<Arc<Resynced>>,
    dropped: Option<Arc<Dropped>>,
    ended: Option<Arc<Ended>>,
}

enum Pending {
    Call(Sender<Result<Value, CoreError>>),
    Watch(Watch),
}

struct Inner {
    writer: Mutex<Stream>,
    shutdown: Stream,
    next_id: AtomicU64,
    pending: Mutex<HashMap<u64, Pending>>,
    subs: Mutex<HashMap<u64, Watch>>,
    /// Each live subscription's key and the request that opened it last.
    live: Mutex<HashMap<WatchId, u64>>,
    /// Paused subscriptions and the credit they hold back.
    paused: Mutex<HashMap<WatchId, u64>>,
    shell_pending: Mutex<HashMap<u64, Sender<Value>>>,
    on_shell_event: Mutex<Option<Handler>>,
    /// The activity's own link (`<pkg>.shell`), which takes every shell op the Core's side
    /// does not serve; see [`core_op`].
    route: Mutex<Option<Bridge>>,
    closed: AtomicBool,
    ended: (Mutex<()>, Condvar),
}

#[derive(Clone)]
pub struct Bridge(Arc<Inner>);

pub fn write_frame(out: &mut impl Write, channel: u8, payload: &[u8]) -> std::io::Result<()> {
    let mut frame = Vec::with_capacity(payload.len() + 5);
    frame.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    frame.push(channel);
    frame.extend_from_slice(payload);
    out.write_all(&frame)?;
    out.flush()
}

pub fn read_frame(input: &mut impl Read) -> std::io::Result<(u8, Vec<u8>)> {
    let mut head = [0u8; 5];
    input.read_exact(&mut head)?;
    let len = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
    if len > MAX_FRAME {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "frame too large",
        ));
    }
    let mut payload = vec![0u8; len];
    input.read_exact(&mut payload)?;
    Ok((head[4], payload))
}

/// The shell's abstract socket name: `<applicationId>.ui`. The application id is read from
/// the data directory (`/data/user/0/<applicationId>/files`), so a `.dev` build talks to its own shell.
pub fn socket_name(files_dir: &str) -> String {
    let package = std::path::Path::new(files_dir)
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .filter(|n| n.contains('.'))
        .unwrap_or("season.us.ci.cat");
    format!("{package}.ui")
}

/// `<applicationId>.shell`: the activity's socket, in the UI's own process.
pub fn shell_socket_name(files_dir: &str) -> String {
    let ui = socket_name(files_dir);
    format!("{}.shell", ui.trim_end_matches(".ui"))
}

/// The ops the Core's process answers on `<pkg>.ui`: the run, its tickets, the quick start
/// state and what the agent reads. Every other op is the activity's.
pub fn core_op(op: &str) -> bool {
    matches!(
        op,
        "hello"
            | "ui.ready"
            | "vpn.state"
            | "vpn.runTime"
            | "vpn.begin"
            | "vpn.start"
            | "vpn.sync"
            | "vpn.stop"
            | "park.enter"
            | "park.leave"
            | "app.restart"
            | "app.clearPreferences"
            | "wifi.ssid"
            | "proc.memory"
    )
}

impl Bridge {
    #[cfg(target_os = "android")]
    pub fn connect(name: &str) -> std::io::Result<Self> {
        use std::os::android::net::SocketAddrExt;
        use std::os::unix::net::SocketAddr;
        let addr = SocketAddr::from_abstract_name(name.as_bytes())?;
        Self::start(Stream::connect_addr(&addr)?)
    }

    #[cfg(all(not(target_os = "android"), target_os = "linux"))]
    pub fn connect(name: &str) -> std::io::Result<Self> {
        use std::os::linux::net::SocketAddrExt;
        use std::os::unix::net::SocketAddr;
        let addr = SocketAddr::from_abstract_name(name.as_bytes())?;
        Self::start(Stream::connect_addr(&addr)?)
    }

    fn start(stream: Stream) -> std::io::Result<Self> {
        let reader = stream.try_clone()?;
        let shutdown = stream.try_clone()?;
        let inner = Arc::new(Inner {
            writer: Mutex::new(stream),
            shutdown,
            next_id: AtomicU64::new(1),
            pending: Mutex::new(HashMap::new()),
            subs: Mutex::new(HashMap::new()),
            live: Mutex::new(HashMap::new()),
            paused: Mutex::new(HashMap::new()),
            shell_pending: Mutex::new(HashMap::new()),
            on_shell_event: Mutex::new(None),
            route: Mutex::new(None),
            closed: AtomicBool::new(false),
            ended: (Mutex::new(()), Condvar::new()),
        });
        let bridge = Bridge(inner);
        let weak = Arc::downgrade(&bridge.0);
        std::thread::Builder::new()
            .name("ui-bridge".into())
            .spawn(move || {
                let mut reader = reader;
                while let Ok((channel, payload)) = read_frame(&mut reader) {
                    let Some(inner) = weak.upgrade() else { break };
                    let _ = crate::panics::catch(|| Bridge(inner).dispatch(channel, &payload));
                }
                if let Some(inner) = weak.upgrade() {
                    Bridge(inner).fail_all("the shell closed the connection");
                }
            })?;
        Ok(bridge)
    }

    pub fn is_closed(&self) -> bool {
        self.0.closed.load(Ordering::SeqCst)
    }

    /// Sleeps until the link closes or [limit] passes, and says whether it closed.
    pub fn wait_closed(&self, limit: Duration) -> bool {
        let (lock, ended) = &self.0.ended;
        let guard = lock.locked();
        if self.is_closed() {
            return true;
        }
        drop(ended.wait_timeout(guard, limit));
        self.is_closed()
    }

    fn mark_closed(&self) {
        self.0.closed.store(true, Ordering::SeqCst);
        let (lock, ended) = &self.0.ended;
        let _guard = lock.locked();
        ended.notify_all();
    }

    pub fn close(&self) {
        let _ = self.0.shutdown.shutdown(std::net::Shutdown::Both);
        self.fail_all("closed");
    }

    pub fn set_shell_listener(&self, handler: Handler) {
        *self.0.on_shell_event.locked() = Some(handler);
    }

    /// Sends the activity's ops to `shell` from here on; None (or a closed link) keeps them here.
    pub fn route_shell(&self, shell: Option<Bridge>) {
        *self.0.route.locked() = shell;
    }

    fn shell_route(&self, op: &str) -> Option<Bridge> {
        if core_op(op) {
            return None;
        }
        self.0.route.locked().clone().filter(|b| !b.is_closed())
    }

    fn send(&self, channel: u8, value: &Value) -> Result<(), String> {
        let bytes = serde_json::to_vec(value).map_err(|e| e.to_string())?;
        let mut w = self.0.writer.locked();
        write_frame(&mut *w, channel, &bytes).map_err(|e| {
            self.mark_closed();
            e.to_string()
        })
    }

    fn fail_all(&self, why: &str) {
        self.mark_closed();
        let pending: Vec<_> = self.0.pending.locked().drain().collect();
        let mut ended: HashMap<WatchId, Arc<Ended>> = HashMap::new();
        for (_, p) in pending {
            match p {
                Pending::Call(tx) => {
                    let _ = tx.send(Err(CoreError::local(why)));
                }
                Pending::Watch(w) => {
                    if let Some(e) = w.ended {
                        ended.insert(w.key, e);
                    }
                }
            }
        }
        self.0.shell_pending.locked().clear();
        let mut live = self.0.live.locked();
        live.clear();
        for (_, w) in self.0.subs.locked().drain() {
            if let Some(e) = w.ended {
                ended.insert(w.key, e);
            }
        }
        self.0.paused.locked().clear();
        drop(live);
        for e in ended.values() {
            e();
        }
        if let Some(h) = self.0.on_shell_event.locked().as_ref() {
            h(json!({"ev": "closed"}));
        }
    }

    fn dispatch(&self, channel: u8, payload: &[u8]) {
        let Ok(message) = serde_json::from_slice::<Value>(payload) else {
            return;
        };
        match channel {
            CH_CORE => self.dispatch_core(message),
            CH_SHELL => {
                if let Some(id) = message.get("id").and_then(Value::as_u64) {
                    if let Some(tx) = self.0.shell_pending.locked().remove(&id) {
                        let _ = tx.send(message);
                    }
                } else if let Some(h) = self.0.on_shell_event.locked().as_ref() {
                    h(message);
                }
            }
            _ => {}
        }
    }

    fn dispatch_core(&self, message: Value) {
        if let Some(id) = message.get("id").and_then(Value::as_u64) {
            let Some(entry) = self.0.pending.locked().remove(&id) else {
                return;
            };
            let result = match message.get("error") {
                Some(error) => Err(CoreError::of(error)),
                None => Ok(message.get("result").cloned().unwrap_or(Value::Null)),
            };
            match entry {
                Pending::Call(tx) => {
                    let _ = tx.send(result);
                }
                Pending::Watch(watch) => {
                    let handler = watch.handler.clone();
                    let live = self.0.live.locked();
                    if live.get(&watch.key) != Some(&id) {
                        return;
                    }
                    let Ok(opened) = result else {
                        drop(live);
                        if let Some(ended) = &watch.ended {
                            ended();
                        }
                        return;
                    };
                    if let Some(sub) = opened.get("sub").and_then(Value::as_u64) {
                        self.0.subs.locked().insert(sub, watch);
                    }
                    drop(live);
                    if let Some(snapshot) = opened.get("snapshot") {
                        if !snapshot.is_null() {
                            handler(snapshot.clone());
                        }
                    }
                }
            }
            return;
        }
        if message.get("method").and_then(Value::as_str) != Some("$/event") {
            return;
        }
        let Some(params) = message.get("params") else {
            return;
        };
        let Some(sub) = params.get("sub").and_then(Value::as_u64) else {
            return;
        };
        if params.get("resync").and_then(Value::as_bool) == Some(true) {
            let Some(watch) = self.0.subs.locked().remove(&sub) else {
                return;
            };
            if let Some(resynced) = &watch.resynced {
                resynced();
            }
            let bridge = self.clone();
            std::thread::spawn(move || {
                std::thread::sleep(RESYNC_PAUSE);
                if !bridge.is_closed() {
                    let _ = bridge.open(watch, false);
                }
            });
            return;
        }
        let watch = self
            .0
            .subs
            .locked()
            .get(&sub)
            .map(|w| (w.handler.clone(), w.key, w.dropped.clone()));
        let Some((handler, key, dropped)) = watch else {
            return;
        };
        let lost = params.get("dropped").and_then(Value::as_u64).unwrap_or(0);
        if let (Some(dropped), true) = (dropped, lost > 0) {
            dropped(lost);
        }
        let Some(data) = params.get("data") else {
            return;
        };
        // A pull stream samples only on credit, so a handler that panics still returns it.
        let _ = crate::panics::catch(|| match data {
            Value::Array(items) => items.iter().for_each(|item| handler(item.clone())),
            other => handler(other.clone()),
        });
        {
            let mut paused = self.0.paused.locked();
            if let Some(owed) = paused.get_mut(&key) {
                *owed += 1;
                return;
            }
        }
        let _ = self.notify("$/credit", json!({"sub": sub, "n": 1}));
    }

    /// Dart's `StreamSubscription.pause` over a credit stream: the batches already granted
    /// still arrive, then the Core holds the rest (counting what its queue drops).
    pub fn pause(&self, key: WatchId) {
        self.0.paused.locked().entry(key).or_insert(0);
    }

    pub fn resume(&self, key: WatchId) {
        let Some(owed) = self.0.paused.locked().remove(&key) else {
            return;
        };
        let sub = self
            .0
            .subs
            .locked()
            .iter()
            .find(|(_, w)| w.key == key)
            .map(|(sub, _)| *sub);
        if let (Some(sub), true) = (sub, owed > 0) {
            let _ = self.notify("$/credit", json!({"sub": sub, "n": owed}));
        }
    }

    fn envelope(id: u64, method: &str, params: Value) -> Value {
        let mut m = Map::new();
        m.insert("jsonrpc".into(), "2.0".into());
        m.insert("id".into(), id.into());
        m.insert("method".into(), method.into());
        if !params.is_null() {
            m.insert("params".into(), params);
        }
        Value::Object(m)
    }

    pub fn notify(&self, method: &str, params: Value) -> Result<(), String> {
        self.send(
            CH_CORE,
            &json!({"jsonrpc": "2.0", "method": method, "params": params}),
        )
    }

    /// A Core call; blocks the calling thread, so never call it on the UI thread.
    pub fn call(&self, method: &str, params: Value, timeout: Duration) -> Result<Value, String> {
        self.call_coded(method, params, timeout)
            .map_err(|e| e.message)
    }

    pub fn call_coded(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, CoreError> {
        if self.is_closed() {
            return Err(CoreError::local("未连接到内核"));
        }
        let id = self.0.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = channel();
        self.0.pending.locked().insert(id, Pending::Call(tx));
        if let Err(e) = self.send(CH_CORE, &Self::envelope(id, method, params)) {
            self.0.pending.locked().remove(&id);
            return Err(CoreError::local(e));
        }
        match rx.recv_timeout(timeout) {
            Ok(r) => r,
            Err(_) => {
                self.0.pending.locked().remove(&id);
                Err(CoreError::local(format!("{method} 超时")))
            }
        }
    }

    /// Subscribes to a stream method with the default credit; the handler runs on the bridge thread.
    pub fn watch(&self, method: &str, params: Value, handler: Handler) -> Result<WatchId, String> {
        self.open(
            Watch {
                key: self.0.next_id.fetch_add(1, Ordering::SeqCst),
                method: method.into(),
                params,
                handler: Arc::new(handler),
                resynced: None,
                dropped: None,
                ended: None,
            },
            true,
        )
    }

    /// `watch`, with `resynced` run whenever events were lost before the stream reopens.
    pub fn watch_resyncing(
        &self,
        method: &str,
        params: Value,
        handler: Handler,
        resynced: Resynced,
    ) -> Result<WatchId, String> {
        self.open(
            Watch {
                key: self.0.next_id.fetch_add(1, Ordering::SeqCst),
                method: method.into(),
                params,
                handler: Arc::new(handler),
                resynced: Some(Arc::new(resynced)),
                dropped: None,
                ended: None,
            },
            true,
        )
    }

    /// `watch`, with `dropped` told how many events each frame left out.
    pub fn watch_counting(
        &self,
        method: &str,
        params: Value,
        handler: Handler,
        dropped: Dropped,
    ) -> Result<WatchId, String> {
        self.open(
            Watch {
                key: self.0.next_id.fetch_add(1, Ordering::SeqCst),
                method: method.into(),
                params,
                handler: Arc::new(handler),
                resynced: None,
                dropped: Some(Arc::new(dropped)),
                ended: None,
            },
            true,
        )
    }

    /// `watch`, with `ended` run once if the Core refuses the stream or the link closes.
    pub fn watch_ending(
        &self,
        method: &str,
        params: Value,
        handler: Handler,
        ended: Ended,
    ) -> Result<WatchId, String> {
        self.open(
            Watch {
                key: self.0.next_id.fetch_add(1, Ordering::SeqCst),
                method: method.into(),
                params,
                handler: Arc::new(handler),
                resynced: None,
                dropped: None,
                ended: Some(Arc::new(ended)),
            },
            true,
        )
    }

    /// A reopen after a resync goes ahead only while the subscription is still wanted.
    fn open(&self, watch: Watch, first: bool) -> Result<WatchId, String> {
        let id = self.0.next_id.fetch_add(1, Ordering::SeqCst);
        let key = watch.key;
        let mut params = match watch.params.clone() {
            Value::Object(m) => m,
            _ => Map::new(),
        };
        params.insert("credit".into(), INITIAL_CREDIT.into());
        let envelope = Self::envelope(id, &watch.method, Value::Object(params));
        {
            let mut live = self.0.live.locked();
            if !first && !live.contains_key(&key) {
                return Ok(key);
            }
            live.insert(key, id);
            self.0.pending.locked().insert(id, Pending::Watch(watch));
        }
        self.send(CH_CORE, &envelope).map(|()| key)
    }

    /// Ends a subscription: the Core is told to cancel the request that opened it, and
    /// nothing it still sends reaches the handler.
    pub fn unwatch(&self, key: WatchId) {
        let id = {
            let mut live = self.0.live.locked();
            let Some(id) = live.remove(&key) else { return };
            self.0.pending.locked().remove(&id);
            self.0.subs.locked().retain(|_, w| w.key != key);
            self.0.paused.locked().remove(&key);
            id
        };
        if !self.is_closed() {
            let _ = self.notify("$/cancel", json!({"id": id}));
        }
    }

    /// A shell command; the answer is the shell's JSON object.
    pub fn shell(&self, op: &str, mut body: Value, timeout: Duration) -> Result<Value, String> {
        if let Some(shell) = self.shell_route(op) {
            return shell.shell(op, body, timeout);
        }
        if self.is_closed() {
            return Err("未连接到应用外壳".into());
        }
        let id = self.0.next_id.fetch_add(1, Ordering::SeqCst);
        if !body.is_object() {
            body = json!({});
        }
        body["id"] = id.into();
        body["op"] = op.into();
        let (tx, rx) = channel();
        self.0.shell_pending.locked().insert(id, tx);
        self.send(CH_SHELL, &body)?;
        let answer = rx.recv_timeout(timeout).map_err(|_| {
            self.0.shell_pending.locked().remove(&id);
            format!("{op} 超时")
        })?;
        if answer.get("ok").and_then(Value::as_bool) == Some(true) {
            Ok(answer)
        } else {
            Err(answer
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("失败")
                .to_string())
        }
    }
}

/// `CoreMethodException`: `kind` and `reason` are empty for a failure on this side.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CoreError {
    pub kind: String,
    pub reason: String,
    pub message: String,
}

impl CoreError {
    pub fn of(error: &Value) -> CoreError {
        let field = |key: &str| {
            error
                .pointer(&format!("/data/{key}"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        CoreError {
            kind: field("kind"),
            reason: field("reason"),
            message: error_text(error),
        }
    }

    pub fn local(message: impl Into<String>) -> CoreError {
        CoreError {
            kind: String::new(),
            reason: String::new(),
            message: message.into(),
        }
    }

    pub fn is_rejected(&self) -> bool {
        self.kind == "rejected"
    }
}

/// The Core's error object as one line: the first issue's message, else the message.
pub fn error_text(error: &Value) -> String {
    error
        .pointer("/data/issues/0/message")
        .and_then(Value::as_str)
        .or_else(|| error.get("message").and_then(Value::as_str))
        .unwrap_or("unknown error")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_round_trip() {
        let mut buf = Vec::new();
        write_frame(&mut buf, 1, br#"{"op":"vpn.state"}"#).unwrap();
        assert_eq!(&buf[..5], &[0, 0, 0, 18, 1]);
        let (ch, payload) = read_frame(&mut buf.as_slice()).unwrap();
        assert_eq!(ch, 1);
        assert_eq!(payload, br#"{"op":"vpn.state"}"#);
    }

    #[test]
    fn ops_split_between_the_core_and_the_activity() {
        assert_eq!(
            shell_socket_name("/data/user/0/season.us.ci.cat/files"),
            "season.us.ci.cat.shell"
        );
        assert!(core_op("vpn.begin") && core_op("vpn.start") && core_op("wifi.ssid"));
        assert!(core_op("proc.memory"));
        assert!(!core_op("vpn.prepare") && !core_op("vpn.prepare.cancel"));
        assert!(!core_op("clipboard.set") && !core_op("wifi.permission"));
    }

    #[test]
    fn socket_name_follows_the_package() {
        assert_eq!(
            socket_name("/data/user/0/season.us.ci.cat/files"),
            "season.us.ci.cat.ui"
        );
        assert_eq!(
            socket_name("/data/user/0/season.us.ci.cat.dev/files"),
            "season.us.ci.cat.dev.ui"
        );
        assert_eq!(socket_name("/tmp/x"), "season.us.ci.cat.ui");
    }

    #[test]
    fn core_error_prefers_the_issue() {
        let e = json!({"code": 1, "message": "invalid", "data": {"kind": "invalid", "issues": [{"message": "bad proxy"}]}});
        assert_eq!(error_text(&e), "bad proxy");
        assert!(!CoreError::of(&e).is_rejected());
        let r = json!({"code": -32011, "message": "m", "data": {"kind": "rejected", "reason": "rule_set_empty"}});
        let r = CoreError::of(&r);
        assert!(r.is_rejected());
        assert_eq!(
            (r.reason.as_str(), r.message.as_str()),
            ("rule_set_empty", "m")
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_resync_opens_the_stream_again() {
        let (ours, mut theirs) = Stream::pair().unwrap();
        theirs
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let bridge = Bridge::start(ours).unwrap();
        let resyncs = Arc::new(AtomicU64::new(0));
        let r = resyncs.clone();
        let params = json!({"delays": false});
        let counted = Box::new(move || {
            r.fetch_add(1, Ordering::SeqCst);
        });
        bridge
            .watch_resyncing("events.watch", params, Box::new(|_| {}), counted)
            .unwrap();
        let read = |s: &mut Stream| -> Value {
            let (channel, payload) = read_frame(s).unwrap();
            assert_eq!(channel, CH_CORE);
            serde_json::from_slice(&payload).unwrap()
        };
        let send = |s: &mut Stream, v: Value| {
            write_frame(s, CH_CORE, &serde_json::to_vec(&v).unwrap()).unwrap();
        };
        let first = read(&mut theirs);
        assert_eq!(first["method"], "events.watch");
        send(
            &mut theirs,
            json!({"jsonrpc": "2.0", "id": first["id"], "result": {"sub": 7}}),
        );
        send(
            &mut theirs,
            json!({"jsonrpc": "2.0", "method": "$/event", "params": {"sub": 7, "resync": true}}),
        );
        let again = read(&mut theirs);
        assert_eq!(again["method"], "events.watch");
        assert_eq!(again["params"]["delays"], false);
        assert_ne!(again["id"], first["id"]);
        assert_eq!(resyncs.load(Ordering::SeqCst), 1);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn unwatching_cancels_the_stream_and_drops_its_events() {
        let (ours, mut theirs) = Stream::pair().unwrap();
        theirs
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let bridge = Bridge::start(ours).unwrap();
        let seen = Arc::new(AtomicU64::new(0));
        let s = seen.clone();
        let key = bridge
            .watch(
                "log.watch",
                json!({}),
                Box::new(move |_| {
                    s.fetch_add(1, Ordering::SeqCst);
                }),
            )
            .unwrap();
        let read = |s: &mut Stream| -> Value {
            let (_, payload) = read_frame(s).unwrap();
            serde_json::from_slice(&payload).unwrap()
        };
        let send = |s: &mut Stream, v: Value| {
            write_frame(s, CH_CORE, &serde_json::to_vec(&v).unwrap()).unwrap();
        };
        let opened = read(&mut theirs);
        send(
            &mut theirs,
            json!({"jsonrpc": "2.0", "id": opened["id"], "result": {"sub": 3}}),
        );
        let event = json!({"jsonrpc": "2.0", "method": "$/event", "params": {"sub": 3, "data": {"text": "a"}}});
        send(&mut theirs, event.clone());
        let credit = read(&mut theirs);
        assert_eq!(credit["method"], "$/credit");
        assert_eq!(seen.load(Ordering::SeqCst), 1);

        bridge.unwatch(key);
        let cancel = read(&mut theirs);
        assert_eq!(cancel["method"], "$/cancel");
        assert_eq!(cancel["params"]["id"], opened["id"]);
        send(&mut theirs, event);
        send(
            &mut theirs,
            json!({"jsonrpc": "2.0", "method": "$/event", "params": {"sub": 3, "resync": true}}),
        );
        bridge.unwatch(key);
        std::thread::sleep(RESYNC_PAUSE * 4);
        theirs
            .set_read_timeout(Some(Duration::from_millis(100)))
            .unwrap();
        assert!(read_frame(&mut theirs).is_err());
        assert_eq!(seen.load(Ordering::SeqCst), 1);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_closed_link_ends_its_streams() {
        let (ours, mut theirs) = Stream::pair().unwrap();
        theirs
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let bridge = Bridge::start(ours).unwrap();
        let (tx, rx) = channel();
        let tx = Mutex::new(tx);
        bridge
            .watch_ending(
                "delay.run",
                json!({}),
                Box::new(|_| {}),
                Box::new(move || {
                    let _ = tx.locked().send(());
                }),
            )
            .unwrap();
        let (_, payload) = read_frame(&mut theirs).unwrap();
        let opened: Value = serde_json::from_slice(&payload).unwrap();
        let answer = json!({"jsonrpc": "2.0", "id": opened["id"], "result": {"sub": 9}});
        write_frame(&mut theirs, CH_CORE, answer.to_string().as_bytes()).unwrap();
        drop(theirs);
        assert!(rx.recv_timeout(Duration::from_secs(5)).is_ok());
        assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
        assert!(bridge.is_closed());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_paused_stream_holds_its_credit_until_resumed() {
        let (ours, mut theirs) = Stream::pair().unwrap();
        theirs
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let bridge = Bridge::start(ours).unwrap();
        let seen = Arc::new(AtomicU64::new(0));
        let s = seen.clone();
        let key = bridge
            .watch(
                "dns.watch",
                json!({}),
                Box::new(move |_| {
                    s.fetch_add(1, Ordering::SeqCst);
                }),
            )
            .unwrap();
        let read = |s: &mut Stream| -> Value {
            let (_, payload) = read_frame(s).unwrap();
            serde_json::from_slice(&payload).unwrap()
        };
        let send = |s: &mut Stream, v: Value| {
            write_frame(s, CH_CORE, &serde_json::to_vec(&v).unwrap()).unwrap();
        };
        let opened = read(&mut theirs);
        send(
            &mut theirs,
            json!({"jsonrpc": "2.0", "id": opened["id"], "result": {"sub": 5}}),
        );
        bridge.pause(key);
        let event =
            json!({"jsonrpc": "2.0", "method": "$/event", "params": {"sub": 5, "data": [{}]}});
        send(&mut theirs, event.clone());
        send(&mut theirs, event);
        theirs
            .set_read_timeout(Some(Duration::from_millis(200)))
            .unwrap();
        assert!(read_frame(&mut theirs).is_err());
        assert_eq!(seen.load(Ordering::SeqCst), 2);
        theirs
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        bridge.resume(key);
        let credit = read(&mut theirs);
        assert_eq!(credit["method"], "$/credit");
        assert_eq!(credit["params"]["sub"], 5);
        assert_eq!(credit["params"]["n"], 2);
    }
}
