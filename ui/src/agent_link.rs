//! The window's line to the background agent, and the agent's end of it: an abstract socket
//! named `<applicationId>.agent` carrying one JSON object per line. A request is
//! `{"id", "op", ...}` and its answer `{"id", "ok", ...}` or `{"id", "ok": false, "error"}`;
//! anything with `"ev"` is an event the agent sends every window. Only this app's uid connects.

use crate::panics::LockExt;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{SocketAddr, UnixListener, UnixStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// `<applicationId>.agent`, beside the shell's `bridge::socket_name`.
pub fn socket_name(files_dir: &str) -> String {
    let ui = crate::bridge::socket_name(files_dir);
    format!("{}.agent", ui.trim_end_matches(".ui"))
}

fn address(name: &str) -> std::io::Result<SocketAddr> {
    #[cfg(target_os = "android")]
    use std::os::android::net::SocketAddrExt;
    #[cfg(all(not(target_os = "android"), target_os = "linux"))]
    use std::os::linux::net::SocketAddrExt;
    SocketAddr::from_abstract_name(name.as_bytes())
}

/// The peer runs as this app: the abstract namespace is shared by every app.
fn same_uid(stream: &UnixStream) -> bool {
    use std::os::fd::AsRawFd;
    let mut cred = libc::ucred {
        pid: 0,
        uid: u32::MAX,
        gid: 0,
    };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: `cred` and `len` are this frame's, sized for SO_PEERCRED's answer.
    let got = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut cred as *mut libc::ucred).cast(),
            &mut len,
        )
    };
    // SAFETY: getuid has no preconditions.
    got == 0 && cred.uid == unsafe { libc::getuid() }
}

fn write_line(stream: &Mutex<UnixStream>, value: &Value) -> bool {
    let mut line = value.to_string();
    line.push('\n');
    stream.locked().write_all(line.as_bytes()).is_ok()
}

/// How long the agent waits on a window that stopped reading (a frozen or cached process)
/// before it drops that window, so an event or an answer never holds up an apply.
const CLIENT_WRITE_LIMIT: Duration = Duration::from_secs(5);

/// `write_line` on the agent's side: a window it could not write to whole is shut out, as a
/// line cut short would garble the next; the window reconnects and reads the state again.
fn write_or_drop(stream: &Mutex<UnixStream>, value: &Value) -> bool {
    let sent = write_line(stream, value);
    if !sent {
        let _ = stream.locked().shutdown(std::net::Shutdown::Both);
    }
    sent
}

type EventHandler = Box<dyn Fn(Value) + Send + Sync>;

/// The window's end.
pub struct AgentLink {
    writer: Mutex<UnixStream>,
    shutdown: UnixStream,
    next: AtomicU64,
    pending: Mutex<HashMap<u64, mpsc::Sender<Value>>>,
    closed: AtomicBool,
}

impl AgentLink {
    /// Events arrive on the link's own reader thread, in order.
    pub fn connect(name: &str, on_event: EventHandler) -> std::io::Result<Arc<AgentLink>> {
        let stream = UnixStream::connect_addr(&address(name)?)?;
        let reader = stream.try_clone()?;
        let shutdown = stream.try_clone()?;
        let link = Arc::new(AgentLink {
            writer: Mutex::new(stream),
            shutdown,
            next: AtomicU64::new(1),
            pending: Mutex::new(HashMap::new()),
            closed: AtomicBool::new(false),
        });
        let weak = Arc::downgrade(&link);
        std::thread::Builder::new()
            .name("agent-link".into())
            .spawn(move || {
                for line in BufReader::new(reader).lines() {
                    let Ok(line) = line else { break };
                    let Ok(value) = serde_json::from_str::<Value>(&line) else {
                        continue;
                    };
                    if value.get("ev").is_some() {
                        let _ = crate::panics::catch(|| on_event(value));
                        continue;
                    }
                    let Some(link) = weak.upgrade() else { break };
                    let id = value.get("id").and_then(Value::as_u64).unwrap_or(0);
                    let waiting = link.pending.locked().remove(&id);
                    if let Some(tx) = waiting {
                        let _ = tx.send(value);
                    }
                }
                if let Some(link) = weak.upgrade() {
                    link.closed.store(true, Ordering::SeqCst);
                    link.pending.locked().clear();
                }
            })?;
        Ok(link)
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    pub fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        let _ = self.shutdown.shutdown(std::net::Shutdown::Both);
    }

    pub fn call(&self, op: &str, mut args: Value, timeout: Duration) -> Result<Value, String> {
        // The agent takes the same store lock to answer most requests: asked under it, it
        // would wait on this thread, which waits on it. Refused, loudly in debug builds.
        if crate::store::held_here() {
            debug_assert!(false, "agent {op} called while holding the store lock");
            return Err(format!("agent {op}: called while holding the store lock"));
        }
        if self.is_closed() {
            return Err("后台服务未连接".into());
        }
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        if !args.is_object() {
            args = json!({});
        }
        args["id"] = json!(id);
        args["op"] = json!(op);
        let (tx, rx) = mpsc::channel();
        self.pending.locked().insert(id, tx);
        if !write_line(&self.writer, &args) {
            self.pending.locked().remove(&id);
            self.close();
            return Err("后台服务未连接".into());
        }
        let answer = rx.recv_timeout(timeout).map_err(|_| {
            self.pending.locked().remove(&id);
            if self.is_closed() {
                "后台服务未连接".to_string()
            } else {
                "后台服务无响应".to_string()
            }
        })?;
        if answer.get("ok").and_then(Value::as_bool) == Some(true) {
            Ok(answer)
        } else {
            Err(answer
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("后台服务出错")
                .to_string())
        }
    }
}

impl Drop for AgentLink {
    fn drop(&mut self) {
        let _ = self.shutdown.shutdown(std::net::Shutdown::Both);
    }
}

/// What the agent answers a request with.
pub type Handler = Arc<dyn Fn(&str, &Value) -> Result<Value, String> + Send + Sync>;

/// The agent's end: the windows connected now, which every event goes to.
#[derive(Default)]
pub struct Clients {
    list: Mutex<Vec<Arc<Mutex<UnixStream>>>>,
}

impl Clients {
    pub fn broadcast(&self, event: &Value) {
        self.list.locked().retain(|c| write_or_drop(c, event));
    }

    pub fn count(&self) -> usize {
        self.list.locked().len()
    }

    /// Takes connections on `name` on a thread of its own, each request answered on its own
    /// thread so a long apply holds up nothing else.
    pub fn serve(self: &Arc<Self>, name: &str, handler: Handler) -> std::io::Result<()> {
        let listener = UnixListener::bind_addr(&address(name)?)?;
        let clients = self.clone();
        std::thread::Builder::new()
            .name("agent-accept".into())
            .spawn(move || {
                for stream in listener.incoming() {
                    let Ok(stream) = stream else { continue };
                    if !same_uid(&stream) {
                        continue;
                    }
                    clients.adopt(stream, handler.clone());
                }
            })?;
        Ok(())
    }

    fn adopt(self: &Arc<Self>, stream: UnixStream, handler: Handler) {
        // The socket's, so it holds for every clone written to.
        if stream.set_write_timeout(Some(CLIENT_WRITE_LIMIT)).is_err() {
            return;
        }
        let Ok(reader) = stream.try_clone() else {
            return;
        };
        let writer = Arc::new(Mutex::new(stream));
        self.list.locked().push(writer.clone());
        let clients = self.clone();
        let _ = std::thread::Builder::new()
            .name("agent-client".into())
            .spawn(move || {
                for line in BufReader::new(reader).lines() {
                    let Ok(line) = line else { break };
                    let Ok(request) = serde_json::from_str::<Value>(&line) else {
                        continue;
                    };
                    let (writer, handler) = (writer.clone(), handler.clone());
                    let _ = std::thread::Builder::new()
                        .name("agent-request".into())
                        .spawn(move || answer(&writer, &handler, &request));
                }
                clients.list.locked().retain(|c| !Arc::ptr_eq(c, &writer));
            });
    }
}

fn answer(writer: &Mutex<UnixStream>, handler: &Handler, request: &Value) {
    let op = request.get("op").and_then(Value::as_str).unwrap_or("");
    let outcome = crate::panics::catch(|| handler(op, request))
        .unwrap_or_else(|e| Err(format!("后台服务出错: {e}")));
    let mut reply = match outcome {
        Ok(Value::Object(mut fields)) => {
            fields.insert("ok".into(), json!(true));
            Value::Object(fields)
        }
        Ok(_) => json!({"ok": true}),
        Err(e) => json!({"ok": false, "error": e}),
    };
    if let Some(id) = request.get("id") {
        reply["id"] = id.clone();
    }
    write_or_drop(writer, &reply);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_agent_socket_sits_beside_the_shell_one() {
        assert_eq!(
            socket_name("/data/user/0/season.us.ci.cat.dev/files"),
            "season.us.ci.cat.dev.agent"
        );
    }

    #[test]
    fn a_request_is_answered_and_an_event_reaches_the_window() {
        let name = format!("seasoncat-agent-test-{}", std::process::id());
        let clients = Arc::new(Clients::default());
        let handler: Handler = Arc::new(|op, req| match op {
            "echo" => Ok(json!({"said": req["text"].clone()})),
            _ => Err("unknown op".into()),
        });
        clients.serve(&name, handler).unwrap();
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let link = AgentLink::connect(
            &name,
            Box::new(move |ev| {
                let _ = tx.locked().send(ev);
            }),
        )
        .unwrap();
        let said = link
            .call("echo", json!({"text": "hi"}), Duration::from_secs(5))
            .unwrap();
        assert_eq!(said["said"], "hi");
        let refused = link.call("nope", json!({}), Duration::from_secs(5));
        assert_eq!(refused, Err("unknown op".to_string()));
        for _ in 0..50 {
            if clients.count() > 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        clients.broadcast(&json!({"ev": "profiles"}));
        let ev = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(ev["ev"], "profiles");
        link.close();
    }
}
