//! What runs with no window: downloading profiles and resources, building the config the Core
//! takes and applying it, and the quick start state. The UI's `App` holds one over its store;
//! the background agent holds its own, and is then the only one that applies.

use crate::bridge::Bridge;
use crate::extend::{self, Outbounds};
use crate::mitm::{self, MitmModule, ModuleRead};
use crate::mitm_network::Network;
use crate::panics::LockExt;
use crate::rule_sets::RuleSet;
use crate::store::{self, Store};
use crate::{
    heap, http_capture, items, profile, provider_paths, providers, script, tailscale, Applies,
    Ingest, APPLY, CALL,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

const MIN_APPLY_DEBOUNCE: Duration = Duration::from_secs(2);
const MAX_APPLY_DEBOUNCE: Duration = Duration::from_secs(10);

/// The module reads, by module id and the stamp of what was read.
pub(crate) static MODULES: Mutex<Vec<(String, String, ModuleRead)>> = Mutex::new(Vec::new());
/// `profile.outbounds` of one profile, until the profile updates.
static OUTBOUNDS: Mutex<Option<(String, u64, Outbounds)>> = Mutex::new(None);

/// How an apply that went through ended, for what the window shows after it.
#[derive(Clone, Debug, PartialEq)]
pub enum Applied {
    /// The Core holds this config already; only the host settings went out.
    Kept {
        id: String,
    },
    Full {
        id: String,
    },
    /// The Core turned the config down and runs its default.
    Rejected,
    /// The settings over an empty config, with no profile or one that failed to build.
    Empty {
        ok: bool,
    },
}

impl Applied {
    pub fn to_json(&self) -> Value {
        match self {
            Applied::Kept { id } => json!({"kind": "kept", "id": id}),
            Applied::Full { id } => json!({"kind": "full", "id": id}),
            Applied::Rejected => json!({"kind": "rejected"}),
            Applied::Empty { ok } => json!({"kind": "empty", "ok": ok}),
        }
    }

    pub fn from_json(v: &Value) -> Option<Self> {
        let id = || {
            v.get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        Some(match v.get("kind")?.as_str()? {
            "kept" => Applied::Kept { id: id() },
            "full" => Applied::Full { id: id() },
            "rejected" => Applied::Rejected,
            "empty" => Applied::Empty {
                ok: v.get("ok").and_then(Value::as_bool) == Some(true),
            },
            _ => return None,
        })
    }
}

/// What the engine tells whoever shows it: the window in the UI, the UI's connections in the
/// agent. Every call comes from a worker thread.
pub trait EngineHost: Send + Sync {
    fn toast(&self, _text: String) {}
    fn log(&self, _level: &str, _text: String) {}
    fn failures(&self, _list: Vec<(String, String)>) {}
    fn profiles_changed(&self) {}
    /// A profile's download ended, its sheet may show new counts.
    fn profile_updated(&self, _id: &str) {}
    fn settings_changed(&self) {}
    fn modules_changed(&self) {}
    /// A module that updated asks to be turned on again.
    fn module_consent(&self, _module: &MitmModule) {}
    fn resource_busy(&self, _key: &str, _busy: bool) {}
    fn apply_started(&self) {}
    /// Right before `config.apply` of profile `id`, for the Core's apply guard.
    fn apply_begins(&self, _id: &str) {}
    fn apply_ended(&self, _ok: Option<&str>) {}
    fn applied(&self, _outcome: &Applied) {}
    /// Just before the quick start state is compared and sent.
    fn shared_state_due(&self) {}
    /// An engine that does not apply asks whoever does.
    fn apply_wanted(&self, _force: bool) {}
    /// Likewise for the quick start state, which whoever applies keeps.
    fn sync_wanted(&self) {}
}

struct Debounce {
    deadline: Instant,
    job: Option<Box<dyn FnOnce(Arc<Engine>) + Send>>,
    worker: bool,
}

pub struct Engine {
    pub(crate) home: PathBuf,
    pub(crate) store: store::SharedStore,
    pub(crate) bridge: Mutex<Option<Bridge>>,
    pub(crate) core_home: Mutex<PathBuf>,
    pub(crate) configured: AtomicBool,
    pub(crate) last_apply: Mutex<Option<Value>>,
    /// `lastConfigMd5`: the digest of the config the Core holds, see `profile::config_digest`.
    pub(crate) applied_digest: Mutex<Option<String>>,
    pub(crate) last_push: Mutex<Duration>,
    pub(crate) applies: profile::ApplyTurns,
    pub(crate) force_apply: AtomicBool,
    pub(crate) busy: Mutex<HashSet<String>>,
    /// Profiles asked to update while busy, with the url and age key asked for: they download
    /// once more when it ends if that source differs from the one fetched.
    pub(crate) rerun: Mutex<HashMap<String, (String, String)>>,
    /// The last state `vpn.sync` delivered on this bridge, so an unchanged one is not resent.
    pub(crate) synced_state: Mutex<Option<Value>>,
    pub(crate) inspected: Mutex<Option<(heap::InspectKey, Arc<Value>)>>,
    service_state: Mutex<String>,
    applier: AtomicBool,
    /// The agent's: a change it made itself waits until the Core runs a config, rather
    /// than applying to a Core nobody set up.
    pub(crate) only_when_configured: AtomicBool,
    /// Held while the window restores a backup or clears the data: nothing here downloads,
    /// applies or writes until it lets go, so no stale copy is written back over theirs.
    pub(crate) paused: AtomicBool,
    /// An apply the pause refused, run when it lifts: 1, or 2 when forced.
    held_apply: AtomicU8,
    pub(crate) resources_running: AtomicUsize,
    host: Mutex<Option<Arc<dyn EngineHost>>>,
    debounces: Mutex<HashMap<&'static str, Debounce>>,
    me: Weak<Engine>,
}

const HALTED: &str = "正在恢复或清除数据，稍后再试";

pub(crate) struct Counted<'a>(&'a AtomicUsize);

impl<'a> Counted<'a> {
    pub(crate) fn new(count: &'a AtomicUsize) -> Self {
        count.fetch_add(1, Ordering::SeqCst);
        Counted(count)
    }
}

impl Drop for Counted<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// `isCompiled`: a text set of domains or addresses also keeps an mrs copy for the Core.
pub(crate) fn compiled(s: &RuleSet) -> bool {
    s.is_text() && s.behavior != "classical"
}

fn prepare_downloads(s: &RuleSet, text_exists: bool) -> bool {
    s.is_remote() && !text_exists
}

fn now_ms() -> i64 {
    crate::now_secs() as i64 * 1000
}

impl Engine {
    pub fn new(home: PathBuf, store: Store) -> Arc<Engine> {
        Arc::new_cyclic(|me| Engine {
            home,
            store: store::SharedStore::new(store),
            bridge: Mutex::new(None),
            core_home: Mutex::new(PathBuf::new()),
            configured: AtomicBool::new(false),
            last_apply: Mutex::new(None),
            applied_digest: Mutex::new(None),
            last_push: Mutex::new(Duration::ZERO),
            applies: profile::ApplyTurns::default(),
            force_apply: AtomicBool::new(false),
            busy: Mutex::new(HashSet::new()),
            rerun: Mutex::new(HashMap::new()),
            synced_state: Mutex::new(None),
            inspected: Mutex::new(None),
            service_state: Mutex::new("OFFLINE".into()),
            applier: AtomicBool::new(true),
            only_when_configured: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            held_apply: AtomicU8::new(0),
            resources_running: AtomicUsize::new(0),
            host: Mutex::new(None),
            debounces: Mutex::new(HashMap::new()),
            me: me.clone(),
        })
    }

    pub fn set_host(&self, host: Arc<dyn EngineHost>) {
        *self.host.locked() = Some(host);
    }

    /// Off, `config.apply` is left to whoever the host asks: the agent, while one runs.
    pub fn set_applier(&self, applier: bool) {
        self.applier.store(applier, Ordering::SeqCst);
    }

    pub fn is_applier(&self) -> bool {
        self.applier.load(Ordering::SeqCst)
    }

    fn tell(&self, f: impl FnOnce(&dyn EngineHost)) {
        let host = self.host.locked().clone();
        if let Some(host) = host {
            f(host.as_ref());
        }
    }

    fn arc(&self) -> Option<Arc<Engine>> {
        self.me.upgrade()
    }

    pub(crate) fn spawn_engine(&self, f: impl FnOnce(Arc<Engine>) + Send + 'static) {
        let Some(engine) = self.arc() else { return };
        let _ = std::thread::Builder::new()
            .name("engine-task".into())
            .spawn(move || {
                if let Err(e) = crate::panics::catch(|| f(engine.clone())) {
                    engine.tell(|h| h.log("error", format!("task failed: {e}")));
                }
            });
    }

    /// The last call for `key` within `wait` of the one before runs, once, `wait` after it.
    pub(crate) fn debounce(
        &self,
        key: &'static str,
        wait: Duration,
        f: impl FnOnce(Arc<Engine>) + Send + 'static,
    ) {
        {
            let mut all = self.debounces.locked();
            let slot = all.entry(key).or_insert_with(|| Debounce {
                deadline: Instant::now(),
                job: None,
                worker: false,
            });
            slot.deadline = Instant::now() + wait;
            slot.job = Some(Box::new(f));
            if slot.worker {
                return;
            }
            slot.worker = true;
        }
        let Some(engine) = self.arc() else { return };
        let spawned = std::thread::Builder::new()
            .name("engine-debounce".into())
            .spawn(move || engine.debounce_worker(key));
        if spawned.is_err() {
            if let Some(slot) = self.debounces.locked().get_mut(key) {
                slot.worker = false;
            }
        }
    }

    fn debounce_worker(self: Arc<Self>, key: &'static str) {
        loop {
            let deadline = match self.debounces.locked().get(key) {
                Some(slot) => slot.deadline,
                None => return,
            };
            if let Some(left) = deadline.checked_duration_since(Instant::now()) {
                std::thread::sleep(left);
                continue;
            }
            let job = {
                let mut all = self.debounces.locked();
                let Some(slot) = all.get_mut(key) else { return };
                if slot.deadline > Instant::now() {
                    continue;
                }
                match slot.job.take() {
                    Some(job) => job,
                    None => {
                        slot.worker = false;
                        return;
                    }
                }
            };
            let me = self.clone();
            let _ = crate::panics::catch(move || job(me));
        }
    }

    /// One write at a time to a file the UI and the agent both write (a rule set's, a
    /// profile's), in this process and across both. None when the lock file cannot be made,
    /// which leaves the write unguarded rather than undone.
    /// `ui/core-boot.json`, the Core's apply guard (`core_guard`), whichever process applies.
    pub(crate) fn boot_guard_path(&self) -> PathBuf {
        self.home.join("ui").join("core-boot.json")
    }

    pub(crate) fn file_lock(&self, kind: &str, key: &str) -> Option<crate::flock::FileLock> {
        let dir = self.home.join("ui");
        crate::flock::FileLock::exclusive(&crate::flock::lock_path(&dir, kind, key)).ok()
    }

    pub(crate) fn bridge(&self) -> Result<Bridge, String> {
        self.bridge
            .locked()
            .clone()
            .filter(|b| !b.is_closed())
            .ok_or_else(|| "未连接到内核".to_string())
    }

    pub(crate) fn core_home_or_home(&self) -> PathBuf {
        let core_home = self.core_home.locked().clone();
        if core_home.as_os_str().is_empty() {
            self.home.clone()
        } else {
            core_home
        }
    }

    /// The service's own run state, which routes downloads through the proxy while it runs.
    pub(crate) fn set_service_state(&self, state: &str) {
        *self.service_state.locked() = state.to_string();
        self.sync_download_route();
    }

    pub(crate) fn service_running(&self) -> bool {
        self.service_state.locked().as_str() == "STARTED"
    }

    pub(crate) fn sync_download_route(&self) {
        let general = self.store.locked().state.settings.general.clone();
        profile::set_download_route(profile::DownloadRoute {
            running: self.service_running(),
            mixed_port: general.mixed_port,
            credential: profile::host_credential(),
            user_agent: general.global_ua.clone().unwrap_or_default(),
        });
    }

    pub(crate) fn temp_for(&self, key: &str) -> PathBuf {
        self.store.locked().dir.join(format!("{key}.part.yaml"))
    }

    pub(crate) fn label_of(&self, id: &str) -> String {
        let store = self.store.locked();
        store
            .state
            .profiles
            .iter()
            .find(|p| p.id == id)
            .map(|p| p.label())
            .unwrap_or_default()
    }

    // ------------------------------------------------------------ building

    pub(crate) fn profile_params(
        &self,
        bridge: &Bridge,
        id: &str,
    ) -> Result<(PathBuf, Value), String> {
        let (path, settings, mut own, base, rule_sets, custom, added, targets) = {
            let store = self.store.locked();
            let Some(p) = store.state.profiles.iter().find(|p| p.id == id) else {
                return Err("添加一个配置文件后即可开始使用".into());
            };
            let own = crate::custom_profile::own(&store.state, p);
            let custom = p.is_custom().then(|| p.clone());
            let rule_sets = crate::custom_profile::rule_sets_used(&store.state, p);
            let base = p.is_custom().then(|| {
                crate::custom_profile::base_file(&store.state.settings.custom_proxies, &own)
            });
            (
                store.profile_path(id),
                store.state.settings.clone(),
                own,
                base,
                rule_sets,
                custom,
                extend::added_rules(&store.state, p),
                p.exit_targets.clone(),
            )
        };
        own.rule_providers = self.rule_providers(rule_sets);
        if let Some(p) = custom {
            let store = self.store.locked();
            own.proxy_providers = providers::injected(&store.state, &p, |id| {
                store.profile_path(id).to_string_lossy().into_owned()
            });
        }
        if let Some(base) = &base {
            std::fs::write(&path, serde_json::to_vec(base).unwrap_or_default())
                .map_err(|e| e.to_string())?;
        }
        let scripted = match base {
            Some(_) => None,
            None => self.scripted_profile(bridge, id, &path)?,
        };
        let path = scripted.as_ref().map_or(path, |(p, _)| p.clone());
        let inspect = self.inspect_profile(bridge, &path, CALL)?;
        let match_rules: Vec<String> = inspect
            .get("matchRules")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let policies: BTreeSet<String> = if settings.mitm.enable {
            self.module_exits().into_iter().map(|(e, _)| e).collect()
        } else {
            BTreeSet::new()
        };
        let named = added.iter().any(|r| r.custom_exit) || !policies.is_empty();
        let (names, fallback) = match (&base, &scripted) {
            (None, Some((_, config))) => (
                extend::config_outbounds(config).names(),
                extend::match_target(&script::match_lines(config)),
            ),
            (Some(b), _) => {
                let mut names = extend::config_outbounds(b).names();
                names.extend(
                    own.groups
                        .iter()
                        .filter_map(|g| g.get("name").and_then(Value::as_str).map(str::to_string)),
                );
                (names, extend::match_target(&own.rules))
            }
            (None, None) => (
                if named {
                    self.profile_outbounds(bridge, id, &path)
                        .map(|o| o.names())
                        .unwrap_or_default()
                } else {
                    BTreeSet::new()
                },
                extend::match_target(&match_rules),
            ),
        };
        // `_applyRulesAndGroups`: the tailnet's outbound is an exit while it is joined, and
        // a rule sending to it otherwise is dropped, since the Core would refuse it.
        let mut names = names;
        let mesh = settings.tailscale.enable;
        if mesh {
            names.insert(tailscale::OUTBOUND.to_string());
        }
        let added: Vec<_> = added
            .into_iter()
            .filter(|r| mesh || r.custom_exit || r.target != tailscale::OUTBOUND)
            .collect();
        let lines = extend::overlay_rules(&added, &targets, &names, fallback.as_deref());
        let mut config = inspect.get("config").cloned().unwrap_or(Value::Null);
        if let Ok(n) = id.parse::<i64>() {
            let moves = provider_paths::confine(&mut config, n);
            provider_paths::migrate(&self.core_home.locked().clone(), &moves);
        }
        let mut overlay = profile::overlay_for(
            &config,
            store::mode_name(settings.mode),
            &settings,
            &own,
            lines,
            &self.module_network(),
        );
        let read: HashSet<String> = self
            .enabled_module_reads()
            .into_iter()
            .map(|(m, _)| m.id)
            .collect();
        mitm::turn_off_unread(&mut overlay, &read);
        if !policies.is_empty() {
            if let Some(m) = overlay.get_mut("mitm").and_then(Value::as_object_mut) {
                m.insert(
                    "module-policy".into(),
                    extend::module_policy(&policies, &targets, &names, fallback.as_deref()),
                );
            }
        }
        Ok((path, overlay))
    }

    /// Keyed before the call, so a file written meanwhile reads again next time.
    pub(crate) fn inspect_profile(
        &self,
        bridge: &Bridge,
        path: &Path,
        timeout: Duration,
    ) -> Result<Arc<Value>, String> {
        let key = heap::InspectKey::of(path);
        if let (Some(key), Some((held, answer))) = (&key, &*self.inspected.locked()) {
            if key == held {
                return Ok(answer.clone());
            }
        }
        let answer = Arc::new(bridge.call(
            "profile.inspect",
            json!({"profile": crate::profile_ref(path)}),
            timeout,
        )?);
        *self.inspected.locked() = key.map(|k| (k, answer.clone()));
        Ok(answer)
    }

    pub(crate) fn forget_inspected(&self) {
        *self.inspected.locked() = None;
    }

    pub(crate) fn script_path(&self, id: &str) -> PathBuf {
        self.store
            .locked()
            .dir
            .join("scripts")
            .join(format!("{id}.js"))
    }

    pub(crate) fn profile_script(&self, profile_id: &str) -> Option<String> {
        let id = {
            let store = self.store.locked();
            let p = store.state.profiles.iter().find(|p| p.id == profile_id)?;
            if p.is_custom() {
                return None;
            }
            let id = p.script_id.clone()?;
            store
                .state
                .settings
                .scripts
                .iter()
                .any(|s| s.id == id)
                .then_some(id)?
        };
        let content = std::fs::read_to_string(self.script_path(&id)).ok()?;
        (!content.trim().is_empty()).then_some(content)
    }

    /// The scripted mapping, written beside the profile for the Core; None without a script.
    pub(crate) fn scripted_profile(
        &self,
        bridge: &Bridge,
        profile_id: &str,
        path: &Path,
    ) -> Result<Option<(PathBuf, Value)>, String> {
        let Some(content) = self.profile_script(profile_id) else {
            return Ok(None);
        };
        let read = bridge.call(
            "config.read",
            json!({"profile": crate::profile_ref(path)}),
            CALL,
        )?;
        let config = read.get("config").cloned().unwrap_or(Value::Null);
        let scripted = script::handle_evaluate(&content, &config)?;
        let out = path.with_file_name(format!("{profile_id}.scripted.yaml"));
        std::fs::write(&out, serde_json::to_vec(&scripted).unwrap_or_default())
            .map_err(|e| e.to_string())?;
        Ok(Some((out, scripted)))
    }

    /// `profile.outbounds` of the profile's file, kept until the profile updates.
    pub(crate) fn profile_outbounds(
        &self,
        bridge: &Bridge,
        id: &str,
        path: &Path,
    ) -> Option<Outbounds> {
        self.read_outbounds(bridge, id, path).ok().flatten()
    }

    /// `profile_outbounds` with the Core's error; `None` for a profile no longer listed.
    pub(crate) fn read_outbounds(
        &self,
        bridge: &Bridge,
        id: &str,
        path: &Path,
    ) -> Result<Option<Outbounds>, String> {
        let updated = {
            let store = self.store.locked();
            match store.state.profiles.iter().find(|p| p.id == id) {
                Some(p) => p.updated,
                None => return Ok(None),
            }
        };
        if let Some((cid, cu, o)) = OUTBOUNDS.locked().as_ref() {
            if cid == id && *cu == updated {
                return Ok(Some(o.clone()));
            }
        }
        let answer = bridge.call(
            "profile.outbounds",
            json!({"profile": crate::profile_ref(path)}),
            Duration::from_secs(20),
        )?;
        let o = extend::outbounds_of(&answer);
        *OUTBOUNDS.locked() = Some((id.into(), updated, o.clone()));
        Ok(Some(o))
    }

    // ------------------------------------------------------------ modules

    pub(crate) fn modules_dir(&self) -> PathBuf {
        self.core_home.locked().join("mitm").join("modules")
    }

    pub(crate) fn module_path(&self, m: &MitmModule) -> PathBuf {
        self.modules_dir().join(m.file_name())
    }

    /// `readMitmModule`: the Core reads the text with these argument values.
    pub(crate) fn read_text(
        &self,
        text: &str,
        arguments: &BTreeMap<String, String>,
        attachments: &BTreeMap<String, String>,
    ) -> Result<ModuleRead, String> {
        let language = mitm::LANGUAGE;
        let answer = self.bridge()?.call(
            "mitm.readModule",
            json!({"text": text, "arguments": arguments, "attachments": attachments, "language": language}),
            CALL,
        )?;
        Ok(mitm::read_module(text, &answer))
    }

    /// `enabledMitmModules`, each read once per version of its file, arguments and attachments.
    pub(crate) fn enabled_module_reads(&self) -> Vec<(MitmModule, ModuleRead)> {
        let settings = self.store.locked().state.settings.clone();
        if !settings.mitm.enable {
            return Vec::new();
        }
        settings
            .mitm_modules
            .iter()
            .filter(|m| m.enabled)
            .filter_map(|m| Some((m.clone(), self.module_read(m).ok()?)))
            .collect()
    }

    /// `mitmModuleContentProvider`: the module read once per version of its file, arguments
    /// and attachments.
    pub(crate) fn module_read(&self, m: &MitmModule) -> Result<ModuleRead, String> {
        let path = self.module_path(m);
        let stamp = std::fs::metadata(&path)
            .map(|md| {
                let at = md
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_nanos());
                format!(
                    "{}:{}:{at}:{:?}:{:?}",
                    m.updated,
                    md.len(),
                    m.arguments,
                    m.attachments()
                )
            })
            .unwrap_or_default();
        let cached = MODULES
            .locked()
            .iter()
            .find(|(id, s, _)| *id == m.id && *s == stamp)
            .map(|(_, _, r)| r.clone());
        if let Some(r) = cached {
            return Ok(r);
        }
        let r = std::fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|text| self.read_text(&text, &m.arguments, &m.attachments()))?;
        let kept: HashSet<String> = self
            .store
            .locked()
            .state
            .settings
            .mitm_modules
            .iter()
            .map(|k| k.id.clone())
            .collect();
        let mut cache = MODULES.locked();
        cache.retain(|(id, _, _)| *id != m.id && kept.contains(id));
        cache.push((m.id.clone(), stamp, r.clone()));
        Ok(r)
    }

    pub(crate) fn module_exits(&self) -> Vec<(String, Vec<String>)> {
        let read: Vec<(String, Vec<String>)> = self
            .enabled_module_reads()
            .into_iter()
            .map(|(m, r)| (m.name, r.named_policies))
            .collect();
        extend::module_exits(&read)
    }

    pub(crate) fn module_network(&self) -> Network {
        let read = self.enabled_module_reads();
        Network::merge(read.iter().map(|(_, r)| &r.network))
    }

    /// `updateModule` as the auto update runs it: read again from its URL, or from its file
    /// for a local one, and kept as it now reads.
    fn refresh_module(&self, m: &MitmModule) -> Result<MitmModule, String> {
        let check = self.store.locked().state.settings.general.check_certificate;
        let source = m.is_remote().then(|| m.url.clone());
        let text = match &source {
            Some(u) => {
                profile::download(u, check).map(|d| String::from_utf8_lossy(&d.bytes).into_owned())
            }
            None => std::fs::read_to_string(self.module_path(m)).map_err(|e| e.to_string()),
        }?;
        let read = self.read_text(&text, &m.arguments, &m.attachments())?;
        if read.is_empty() {
            return Err(mitm::MODULE_INVALID.into());
        }
        let dir = self.modules_dir();
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        std::fs::write(dir.join(m.file_name()), &text).map_err(|e| e.to_string())?;
        let (saved, mitm_on) = {
            let mut store = self.store.locked();
            let current = store
                .state
                .settings
                .mitm_modules
                .iter()
                .find(|x| x.id == m.id)
                .cloned();
            let Some(current) = current else {
                return Ok(m.clone());
            };
            let saved = mitm::saved(&current, &read, source.as_deref(), crate::now_secs());
            if let Some(x) = store
                .state
                .settings
                .mitm_modules
                .iter_mut()
                .find(|x| x.id == saved.id)
            {
                *x = saved.clone();
            }
            store.save();
            (saved, store.state.settings.mitm.enable)
        };
        self.tell(|h| h.modules_changed());
        if mitm_on {
            self.reapply_forced();
        }
        if m.enabled && !saved.enabled {
            self.tell(|h| h.module_consent(&saved));
        }
        Ok(saved)
    }

    /// `autoUpdate`: with MITM on, each remote module past the update interval while
    /// resources update on their own, and any whose file is gone; one run at a time.
    pub(crate) fn auto_update_modules(&self) {
        static RUNNING: AtomicBool = AtomicBool::new(false);
        let settings = self.store.locked().state.settings.clone();
        if !settings.mitm.enable || RUNNING.swap(true, Ordering::SeqCst) {
            return;
        }
        for m in &settings.mitm_modules {
            let missing = !self.module_path(m).exists();
            let Some(due) = mitm::auto_update(
                m,
                missing,
                settings.geo_auto_update,
                settings.geo_update_interval,
                crate::now_secs(),
            ) else {
                continue;
            };
            let result = self.refresh_module(m).and_then(|saved| {
                if due && saved.enabled {
                    self.bridge()?
                        .call("mitm.fetchModule", json!({"name": saved.id}), CALL)?;
                }
                Ok(())
            });
            if let Err(e) = result {
                self.tell(|h| h.log("warning", format!("auto update {}: {e}", m.name)));
            }
        }
        RUNNING.store(false, Ordering::SeqCst);
    }

    // ------------------------------------------------------------ rule sets

    pub(crate) fn rule_sets_dir(&self) -> PathBuf {
        self.core_home.locked().join("providers").join("rules")
    }

    pub(crate) fn rule_sets(&self) -> Vec<RuleSet> {
        self.store.locked().state.settings.rule_sets.clone()
    }

    pub(crate) fn compile_rule_set(
        &self,
        s: RuleSet,
        previous: Option<&RuleSet>,
        content: Option<Vec<u8>>,
        refresh: bool,
    ) -> Result<RuleSet, String> {
        let dir = self.rule_sets_dir();
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let file = s.file_name();
        let _held = self.file_lock("rule", &file);
        let compile = |name: &str| -> Result<RuleSet, String> {
            let info = self
                .bridge()?
                .call("ruleSet.compile", json!({ "name": name }), CALL)?;
            let field =
                |k: &str, d: &str| info.get(k).and_then(Value::as_str).unwrap_or(d).to_string();
            Ok(RuleSet {
                behavior: field("behavior", "classical"),
                format: field("format", "yaml"),
                ..s.clone()
            })
        };
        let mrs = |name: &str| dir.join(format!("{name}.mrs"));
        if let Some(content) = content {
            let staged = format!("{file}.new");
            let result = std::fs::write(dir.join(&staged), &content)
                .map_err(|e| e.to_string())
                .and_then(|_| compile(&staged))
                .and_then(|next| {
                    if compiled(&next) {
                        std::fs::rename(mrs(&staged), mrs(&file)).map_err(|e| e.to_string())?;
                    } else {
                        let _ = std::fs::remove_file(mrs(&file));
                    }
                    std::fs::rename(dir.join(&staged), dir.join(&file))
                        .map_err(|e| e.to_string())?;
                    Ok(next)
                });
            let _ = std::fs::remove_file(dir.join(&staged));
            let _ = std::fs::remove_file(mrs(&staged));
            return result;
        }
        let download =
            s.is_remote() && (refresh || previous.map(RuleSet::file_name) != Some(file.clone()));
        if !download {
            return Ok(s);
        }
        self.compile_stored(s, true)
    }

    /// `_compile`: the stored file compiled again, or downloaded first when `download`.
    fn compile_stored(&self, s: RuleSet, download: bool) -> Result<RuleSet, String> {
        let dir = self.rule_sets_dir();
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let file = s.file_name();
        let mut params = json!({ "name": file });
        if download {
            params["url"] = json!(s.url);
        }
        let info = self.bridge()?.call("ruleSet.compile", params, CALL)?;
        let field = |k: &str, d: &str| info.get(k).and_then(Value::as_str).unwrap_or(d).to_string();
        let next = RuleSet {
            behavior: field("behavior", "classical"),
            format: field("format", "yaml"),
            ..s
        };
        if !compiled(&next) {
            let _ = std::fs::remove_file(dir.join(format!("{file}.mrs")));
        }
        Ok(next)
    }

    /// `_resolveInjectedProviders`' rule sets: each one `prepare`d (fetched or compiled again
    /// when its file is gone) and declared by the file the Core reads.
    pub(crate) fn rule_providers(&self, sets: Vec<RuleSet>) -> serde_json::Map<String, Value> {
        let dir = self.rule_sets_dir();
        let mut out = serde_json::Map::new();
        for s in sets {
            let core_path = |s: &RuleSet| {
                let file = s.file_name();
                dir.join(if compiled(s) {
                    format!("{file}.mrs")
                } else {
                    file
                })
            };
            let s = if core_path(&s).exists() {
                s
            } else {
                let _held = self.file_lock("rule", &s.file_name());
                let download = prepare_downloads(&s, dir.join(s.file_name()).exists());
                match self.compile_stored(s.clone(), download) {
                    Ok(next) => {
                        if next != s {
                            let mut store = self.store.locked();
                            if let Some(x) = store
                                .state
                                .settings
                                .rule_sets
                                .iter_mut()
                                .find(|x| x.id == next.id)
                            {
                                *x = next.clone();
                            }
                            store.save();
                        }
                        next
                    }
                    Err(_) => s,
                }
            };
            out.insert(
                s.label.clone(),
                json!({
                    "type": "file",
                    "path": core_path(&s).to_string_lossy(),
                    "behavior": s.behavior,
                    "format": if compiled(&s) { "mrs" } else { s.format.as_str() },
                }),
            );
        }
        out
    }

    /// `updateRuleProvider` from the resources page: the remote set downloaded again.
    pub(crate) fn update_rule_set(&self, id: &str) -> Result<(), String> {
        let Some(s) = self
            .rule_sets()
            .into_iter()
            .find(|x| x.id == id && x.is_remote())
        else {
            return Ok(());
        };
        let next = self.compile_rule_set(s.clone(), Some(&s), None, true)?;
        if next == s {
            self.reload_if_rule_set_named(&s.label);
            return Ok(());
        }
        self.store_synced_rule_set(next);
        Ok(())
    }

    /// `syncRemote`: true when the download left the set as it was, so the caller has the
    /// Core read it again; a changed set is stored and the profile applied instead.
    pub(crate) fn sync_remote_rule_set(&self, id: &str) -> Result<bool, String> {
        let Some(s) = self
            .rule_sets()
            .into_iter()
            .find(|x| x.id == id && x.is_remote())
        else {
            return Ok(true);
        };
        let next = self.compile_rule_set(s.clone(), Some(&s), None, true)?;
        if next == s {
            return Ok(true);
        }
        self.store_synced_rule_set(next);
        Ok(false)
    }

    fn store_synced_rule_set(&self, next: RuleSet) {
        let label = next.label.clone();
        {
            let mut store = self.store.locked();
            if let Some(x) = store
                .state
                .settings
                .rule_sets
                .iter_mut()
                .find(|x| x.id == next.id)
            {
                *x = next;
            }
            store.save();
        }
        self.tell(|h| h.settings_changed());
        self.apply_if_rule_set_named(&[label], true);
    }

    /// `applyIfReferenced`: the active custom profile applied again when it names a set;
    /// `force` when the set's content changed under the same path.
    pub(crate) fn apply_if_rule_set_named(&self, labels: &[String], force: bool) {
        if !self.active_uses_rule_set(labels) {
            return;
        }
        if force {
            self.reapply_forced();
        } else {
            self.reapply();
        }
    }

    /// `_reloadIfReferenced`: the Core reads the set again, or the profile is applied.
    pub(crate) fn reload_if_rule_set_named(&self, label: &str) {
        if !self.active_uses_rule_set(&[label.to_string()]) {
            return;
        }
        let label = label.to_string();
        self.spawn_engine(move |engine| {
            let reloaded = engine
                .bridge()
                .and_then(|b| b.call("provider.update", json!({"name": label}), CALL));
            if let Err(e) = reloaded {
                engine.tell(|h| h.log("warning", format!("reload {label} failed: {e}")));
                engine.reapply_forced();
            }
        });
    }

    pub(crate) fn active_uses_rule_set(&self, labels: &[String]) -> bool {
        let store = self.store.locked();
        crate::custom_profile::active_uses(&store.state, |s, id| {
            crate::profile_rules::referenced_rule_sets(s, id)
                .iter()
                .any(|n| labels.contains(n))
        })
    }

    // ------------------------------------------------------------ scripts

    /// `_applyIfInUse`: the current profile runs again with the script's new content.
    pub(crate) fn reapply_if_running(&self, id: &str) {
        if items::script_in_use(&self.store.locked().state, id) {
            self.reapply();
        }
    }

    pub(crate) fn write_script(&self, id: &str, url: &str, bytes: &[u8]) -> Result<(), String> {
        std::fs::write(self.script_path(id), bytes).map_err(|e| e.to_string())?;
        {
            let mut store = self.store.locked();
            if let Some(x) = store.state.settings.scripts.iter_mut().find(|x| x.id == id) {
                x.url = Some(url.to_string());
                x.updated = crate::now_secs() * 1000;
            }
            store.save();
        }
        self.tell(|h| h.settings_changed());
        self.reapply_if_running(id);
        Ok(())
    }

    /// `updateScript` for the resources' auto update, which logs rather than toasts.
    pub(crate) fn update_script(&self, id: &str) -> Result<(), String> {
        let settings = self.store.locked().state.settings.clone();
        let Some(url) = settings
            .scripts
            .iter()
            .find(|s| s.id == id)
            .and_then(|s| s.url.clone())
        else {
            return Ok(());
        };
        let d = profile::download(&url, settings.general.check_certificate)?;
        self.write_script(id, &url, &d.bytes)
    }

    // ------------------------------------------------------------ resources

    fn resource_title(&self, key: &str) -> String {
        let settings = self.store.locked().state.settings.clone();
        crate::resources::remote_rule_sets(&settings.rule_sets)
            .into_iter()
            .chain(crate::resources::remote_scripts(&settings.scripts))
            .find(|r| r.key == key)
            .map(|r| r.title)
            .unwrap_or_default()
    }

    /// One remote rule set (`rule:<id>`) or script (`script:<id>`) downloaded again, with
    /// the row marked busy meanwhile.
    pub(crate) fn update_resource(&self, key: &str) -> Result<(), String> {
        // Counted before the check, so a pause either waits for it or refuses it.
        let _running = Counted::new(&self.resources_running);
        self.halted()?;
        self.tell(|h| h.resource_busy(key, true));
        let result = match key.split_once(':') {
            Some(("script", id)) => self.update_script(id),
            Some(("rule", id)) => self.update_rule_set(id),
            _ => Ok(()),
        };
        self.tell(|h| h.resource_busy(key, false));
        result
    }

    /// `ResourcesAction.autoUpdate` for the rule sets and scripts; the geo files are left to
    /// the Core, and the icon sets to the window.
    pub(crate) fn auto_update_resources(&self) {
        let settings = self.store.locked().state.settings.clone();
        if !settings.geo_auto_update {
            return;
        }
        let (hours, now) = (settings.geo_update_interval, crate::now_secs());
        let mut due: Vec<String> = Vec::new();
        for r in crate::resources::remote_scripts(&settings.scripts) {
            if crate::resources::is_due(r.updated, hours, now) {
                due.push(r.key);
            }
        }
        let dir = self.rule_sets_dir();
        for s in settings.rule_sets.iter().filter(|s| s.is_remote()) {
            let updated = modified_secs(&dir.join(s.file_name()));
            if crate::resources::is_due(updated, hours, now) {
                due.push(format!("rule:{}", s.id));
            }
        }
        for key in due {
            if key.starts_with("rule:") && self.bridge().is_err() {
                break;
            }
            if let Err(e) = self.update_resource(&key) {
                let title = self.resource_title(&key);
                self.tell(|h| h.log("warning", format!("auto update {title}: {e}")));
            }
        }
    }

    // ------------------------------------------------------------ profiles

    pub(crate) fn download_source(&self, id: &str) -> Option<(String, String)> {
        let store = self.store.locked();
        store
            .state
            .profiles
            .iter()
            .find(|p| p.id == id && p.is_url())
            .map(|p| (p.url.clone(), p.age_key.clone()))
    }

    pub(crate) fn first_issue(bridge: &Bridge, path: &Path) -> Result<Option<String>, String> {
        let r = bridge.call(
            "config.validate",
            json!({"profile": crate::profile_ref(path)}),
            CALL,
        )?;
        Ok(r.pointer("/issues/0/message")
            .and_then(Value::as_str)
            .map(String::from))
    }

    /// `validateProfile` (FlClash: lib/core/controller.dart) on the file at `path`: an
    /// age-encrypted file is decrypted in place, and a file the Core cannot load as a config
    /// is tried as a share-link list and rewritten into a config of its proxies.
    pub(crate) fn ingest(&self, path: &Path, age_key: &str) -> Result<(), Ingest> {
        let bridge = self.bridge().map_err(Ingest::Failed)?;
        let encrypted = std::fs::File::open(path)
            .and_then(|mut f| {
                let mut head = vec![0u8; profile::AGE_ARMOR_HEADER.len()];
                std::io::Read::read_exact(&mut f, &mut head).map(|_| head)
            })
            .is_ok_and(|head| head == profile::AGE_ARMOR_HEADER);
        if encrypted {
            if age_key.trim().is_empty() {
                return Err(Ingest::NeedKey);
            }
            let plain = bridge
                .call(
                    "config.decrypt",
                    json!({"profile": crate::profile_ref(path), "key": age_key.trim()}),
                    CALL,
                )
                .map_err(Ingest::Failed)?;
            let text = plain.get("text").and_then(Value::as_str).unwrap_or("");
            std::fs::write(path, text).map_err(|e| Ingest::Failed(e.to_string()))?;
        }
        let Some(issue) = Self::first_issue(&bridge, path).map_err(Ingest::Failed)? else {
            return Ok(());
        };
        let converted = bridge
            .call(
                "convert.subscription",
                json!({"profile": crate::profile_ref(path)}),
                CALL,
            )
            .ok()
            .and_then(|r| r.get("proxies").cloned())
            .filter(|p| p.as_array().is_some_and(|a| !a.is_empty()));
        let Some(proxies) = converted else {
            return Err(Ingest::Failed(issue));
        };
        // JSON is YAML, so the Core reads this as a config.
        std::fs::write(
            path,
            serde_json::to_vec(&json!({"proxies": proxies})).unwrap_or_default(),
        )
        .map_err(|e| Ingest::Failed(e.to_string()))?;
        match Self::first_issue(&bridge, path).map_err(Ingest::Failed)? {
            Some(issue) => Err(Ingest::Failed(issue)),
            None => Ok(()),
        }
    }

    /// `Profile.saveFile`: the bytes at `tmp` replace the profile's file once they pass.
    pub(crate) fn save_file(&self, tmp: &Path, id: &str, age_key: &str) -> Result<(), Ingest> {
        let result = self.ingest(tmp, age_key);
        if result.is_err() {
            let _ = std::fs::remove_file(tmp);
            return result;
        }
        let dest = self.store.locked().profile_path(id);
        std::fs::rename(tmp, &dest).map_err(|e| Ingest::Failed(e.to_string()))
    }

    /// `Profile.update`: downloads the url into the profile's file. Returns the
    /// content-disposition name and the subscription info.
    pub(crate) fn download_into(
        &self,
        id: &str,
        url: &str,
        age_key: &str,
    ) -> Result<(Option<String>, store::Subscription), Ingest> {
        let check = self.store.locked().state.settings.general.check_certificate;
        let download = profile::download(url, check).map_err(Ingest::Failed)?;
        let _held = self.file_lock("profile", id);
        let tmp = self.temp_for(id);
        std::fs::write(&tmp, &download.bytes).map_err(|e| Ingest::Failed(e.to_string()))?;
        self.save_file(&tmp, id, age_key)?;
        Ok((
            download.name,
            store::Subscription::parse(download.userinfo.as_deref().unwrap_or("")),
        ))
    }

    /// A profile removed while it downloaded: its file and the Core's state for it go.
    pub(crate) fn clear_effect(&self, id: &str) {
        if self.store.locked().read_only() {
            return;
        }
        let _ = std::fs::remove_file(self.store.locked().profile_path(id));
        let Ok(n) = id.parse::<i64>() else { return };
        self.spawn_engine(move |engine| {
            if let Ok(b) = engine.bridge() {
                let _ = b.call("profile.clearEffect", json!({"profileId": n}), CALL);
            }
        });
    }

    pub(crate) fn download_profile(&self, id: &str) -> Result<Option<Applies>, String> {
        let Some(mut source) = self.download_source(id) else {
            return Ok(None);
        };
        {
            let mut busy = self.busy.locked();
            if !busy.insert(id.to_string()) {
                self.rerun.locked().insert(id.to_string(), source);
                return Ok(None);
            }
        }
        self.tell(|h| h.profiles_changed());
        let result = loop {
            let result = self.download_into(id, &source.0, &source.1);
            {
                let mut busy = self.busy.locked();
                let asked = self.rerun.locked().remove(id);
                if asked.is_none_or(|asked| asked == source) {
                    busy.remove(id);
                    break result;
                }
            }
            // An edit changed the url or age key meanwhile: fetch what it asks for now.
            match self.download_source(id) {
                Some(next) => source = next,
                None => {
                    self.busy.locked().remove(id);
                    break result;
                }
            }
        };
        if !self
            .store
            .locked()
            .state
            .profiles
            .iter()
            .any(|p| p.id == id)
        {
            self.clear_effect(id);
            self.tell(|h| h.profiles_changed());
            return Ok(None);
        }
        let outcome = match result {
            Ok((name, sub)) => {
                let active = {
                    let mut store = self.store.locked();
                    let mut renamed = None;
                    let mut label = String::new();
                    if let Some(p) = store.profile_mut(id) {
                        p.updated = crate::now_secs();
                        p.subscription = Some(sub);
                        if p.name.trim().is_empty() {
                            renamed = Some((p.label(), name.unwrap_or_default()));
                        }
                        label = p.label();
                    }
                    if let Some((_, name)) = renamed.as_mut() {
                        let url = store
                            .state
                            .profiles
                            .iter()
                            .find(|p| p.id == id)
                            .map(|p| p.url.clone())
                            .unwrap_or_default();
                        *name = store.state.unique_profile_name(id, name, &url);
                        if let Some(p) = store.profile_mut(id) {
                            p.name = name.clone();
                            label = p.label();
                        }
                    }
                    if let Some((old, new)) = renamed {
                        providers::rename_provider(&mut store.state, &old, &new);
                    }
                    store.save();
                    if store.state.active.as_deref() == Some(id) {
                        Some(Applies::Current)
                    } else {
                        providers::active_uses(&store.state, &label).then_some(Applies::Referenced)
                    }
                };
                Ok(active)
            }
            Err(e) => Err(e.text()),
        };
        self.tell(|h| h.profiles_changed());
        outcome
    }

    /// Refuses work while [Engine::paused].
    pub(crate) fn halted(&self) -> Result<(), String> {
        if self.paused.load(Ordering::SeqCst) {
            Err(HALTED.into())
        } else {
            Ok(())
        }
    }

    /// An apply refused by the pause is kept, forced or not, for [Engine::resume].
    pub(crate) fn hold_if_halted(
        &self,
        force: bool,
        applied: Result<(), String>,
    ) -> Result<(), String> {
        if applied.as_ref().is_err_and(|e| e == HALTED) {
            self.held_apply
                .fetch_max(if force { 2 } else { 1 }, Ordering::SeqCst);
            if self.halted().is_ok() {
                self.run_held_apply();
            }
        }
        applied
    }

    pub(crate) fn resume(&self) {
        self.paused.store(false, Ordering::SeqCst);
        self.run_held_apply();
    }

    fn run_held_apply(&self) {
        match self.held_apply.swap(0, Ordering::SeqCst) {
            2 => self.apply_debounce_forced(),
            1 => self.apply_debounce(),
            _ => {}
        }
    }

    pub(crate) fn update_one(&self, id: &str) -> Result<(), String> {
        self.halted()?;
        match self.download_profile(id)? {
            Some(Applies::Current) => self.request_apply(false),
            Some(Applies::Referenced) => self.request_apply(true),
            None => {}
        }
        self.tell(|h| h.profile_updated(id));
        Ok(())
    }

    /// Every remote profile at once, the failures listed together.
    pub(crate) fn update_all(&self) -> Vec<(String, String)> {
        let ids: Vec<String> = self
            .store
            .locked()
            .state
            .profiles
            .iter()
            .filter(|p| p.is_url())
            .map(|p| p.id.clone())
            .collect();
        let results = profile::run_batch(&ids, profile::MAX_CONCURRENT_IMPORTS, |id| {
            self.update_one(id).err().map(|e| (self.label_of(id), e))
        });
        results.into_iter().flatten().collect()
    }

    /// `_autoUpdateProfilesTask`'s round: the profiles past their interval, then the rule
    /// sets, scripts and modules past theirs.
    pub(crate) fn auto_update_round(&self) {
        if self.halted().is_err() {
            return;
        }
        let now = crate::now_secs();
        let due: Vec<String> = {
            let store = self.store.locked();
            if store.read_only() {
                Vec::new()
            } else {
                store
                    .state
                    .profiles
                    .iter()
                    .filter(|p| p.due(now))
                    .map(|p| p.id.clone())
                    .collect()
            }
        };
        for id in due {
            if let Err(e) = self.update_one(&id) {
                let label = self.label_of(&id);
                self.tell(|h| h.log("warning", format!("{label}: {e}")));
            }
        }
        self.auto_update_resources();
        self.auto_update_modules();
    }

    // ------------------------------------------------------------ applying

    /// A change that needs the config built again: applied here, or asked of the applier.
    pub(crate) fn request_apply(&self, force: bool) {
        if self.only_when_configured.load(Ordering::SeqCst)
            && !self.configured.load(Ordering::SeqCst)
        {
            return;
        }
        if !self.is_applier() {
            self.tell(|h| h.apply_wanted(force));
        } else if force {
            self.apply_debounce_forced();
        } else {
            self.apply_debounce();
        }
    }

    pub(crate) fn reapply(&self) {
        if !self.configured.load(Ordering::SeqCst) {
            return;
        }
        self.request_apply(false);
    }

    pub(crate) fn reapply_forced(&self) {
        if self.configured.load(Ordering::SeqCst) {
            self.request_apply(true);
        }
    }

    pub(crate) fn apply_active(&self) -> Result<(), String> {
        let ticket = self.applies.ticket();
        self.applies.run(ticket, || self.apply_profile(false))
    }

    pub(crate) fn apply_forced(&self) -> Result<(), String> {
        let ticket = self.applies.ticket();
        self.applies.run(ticket, || self.apply_profile(true))
    }

    pub(crate) fn replay_active(&self) -> Result<(), String> {
        *self.applied_digest.locked() = std::fs::read_to_string(self.applied_digest_path()).ok();
        self.apply_active()
    }

    pub(crate) fn apply_debounce(&self) {
        let wait = (*self.last_push.locked()).clamp(MIN_APPLY_DEBOUNCE, MAX_APPLY_DEBOUNCE);
        self.debounce("apply-profile", wait, |engine| {
            let force = engine.force_apply.swap(false, Ordering::SeqCst);
            let applied = if force {
                engine.apply_forced()
            } else {
                engine.apply_active()
            };
            if let Some(e) = engine
                .hold_if_halted(force, applied)
                .err()
                .filter(|e| e != HALTED)
            {
                engine.tell(|h| h.toast(e));
            }
        });
    }

    /// `applyProfileDebounce(force: true)`: same paths, new content, which the digest misses.
    pub(crate) fn apply_debounce_forced(&self) {
        self.force_apply.store(true, Ordering::SeqCst);
        self.apply_debounce();
    }

    pub(crate) fn applied_digest_path(&self) -> PathBuf {
        self.store.locked().dir.join("applied.digest")
    }

    pub(crate) fn digest_of(params: &Value) -> String {
        let path = params.pointer("/profile/path").and_then(Value::as_str);
        profile::config_digest(params, Path::new(path.unwrap_or("")))
    }

    /// Kept for `replay_active` once the Core holds these params.
    pub(crate) fn remember_applied(&self, params: &Value) {
        let digest = Self::digest_of(params);
        let _ = std::fs::write(self.applied_digest_path(), &digest);
        *self.applied_digest.locked() = Some(digest);
    }

    pub(crate) fn forget_applied(&self) {
        *self.applied_digest.locked() = None;
        let _ = std::fs::remove_file(self.applied_digest_path());
    }

    fn patch_host(&self, bridge: &Bridge, params: &Value) {
        let mut host = params["host"].clone();
        host["options"] = params["options"].clone();
        if let Err(e) = bridge.call("config.patch", host, CALL) {
            self.tell(|h| h.log("warning", format!("host settings: {e}")));
        }
    }

    /// The params `config.apply` takes for the profile `id`, as the preview shows them.
    pub(crate) fn build_params(&self, bridge: &Bridge, id: &str) -> Result<Value, String> {
        let (path, overlay) = self.profile_params(bridge, id)?;
        Ok(json!({"profile": crate::profile_ref(&path), "overlay": overlay}))
    }

    pub(crate) fn apply_profile(&self, force: bool) -> Result<(), String> {
        self.halted()?;
        let bridge = self.bridge()?;
        // Building writes the scripted and custom files the apply reads, and the digest
        // follows the apply: all of it once at a time, whichever process runs it.
        let _applying = self.file_lock("apply", "config");
        self.halted()?;
        let (active, settings) = {
            let mut store = self.store.locked();
            if store.recover_missing_profile() {
                store.save();
            }
            let active = store.active().map(|p| (p.id.clone(), p.selection.clone()));
            (active, store.state.settings.clone())
        };
        // `_setupConfig` with no current profile runs the settings over an empty config.
        let Some((id, selection)) = active else {
            return self.apply_empty(&bridge, &settings);
        };
        let missing = {
            let store = self.store.locked();
            store.active().is_some_and(|p| p.is_url()) && !store.profile_path(&id).exists()
        };
        if missing {
            if let Err(e) = self.download_profile(&id) {
                let label = self.label_of(&id);
                self.tell(|h| h.failures(vec![(label, e)]));
            }
        }
        let pushed = Instant::now();
        let (path, overlay) = match self.profile_params(&bridge, &id) {
            Ok(built) => built,
            Err(e) => {
                let _ = self.apply_empty(&bridge, &settings);
                return Err(e);
            }
        };
        let mut params = json!({
            "profile": crate::profile_ref(&path),
            "overlay": overlay,
            "selection": selection,
            "options": profile::options(&settings, http_capture::capturing(&settings.mitm)),
        });
        params["host"] = profile::host_settings(&settings.general);
        let digest = Self::digest_of(&params);
        // The file, not this process's copy: the other process may have applied since.
        let held = std::fs::read_to_string(self.applied_digest_path()).ok();
        *self.applied_digest.locked() = held.clone();
        let same = held.as_deref() == Some(digest.as_str());
        if same && !force && self.configured.load(Ordering::SeqCst) {
            self.patch_host(&bridge, &params);
            *self.last_apply.locked() = Some(params);
            self.sync_shared_state_soon();
            self.tell(|h| h.applied(&Applied::Kept { id: id.clone() }));
            return Ok(());
        }
        self.forget_applied();
        self.tell(|h| h.apply_started());
        self.tell(|h| h.apply_begins(&id));
        let applied = bridge.call_coded("config.apply", params.clone(), APPLY);
        *self.last_push.locked() = pushed.elapsed();
        self.tell(|h| h.apply_ended(applied.as_ref().ok().map(|_| id.as_str())));
        if let Err(e) = applied {
            *self.last_apply.locked() = None;
            // A rejected config leaves the Core on its default, with its own warnings and groups.
            if e.is_rejected() {
                // The digest is gone, so later changes still push a full apply.
                self.configured.store(true, Ordering::SeqCst);
                self.tell(|h| h.applied(&Applied::Rejected));
            }
            return Err(e.message);
        }
        self.remember_applied(&params);
        *self.last_apply.locked() = Some(params);
        self.sync_shared_state_soon();
        self.configured.store(true, Ordering::SeqCst);
        self.tell(|h| h.applied(&Applied::Full { id }));
        Ok(())
    }

    /// `_setupConfig` for a profile that failed to build: the Core drops the old config.
    fn apply_empty(&self, bridge: &Bridge, settings: &store::Settings) -> Result<(), String> {
        *self.last_apply.locked() = None;
        self.forget_applied();
        let params = self.empty_params(settings).ok_or("无法写入空配置")?;
        self.tell(|h| h.apply_started());
        let applied = bridge.call("config.apply", params.clone(), APPLY);
        self.tell(|h| h.apply_ended(None));
        if let Err(e) = applied {
            self.tell(|h| h.applied(&Applied::Empty { ok: false }));
            return Err(e);
        }
        *self.last_apply.locked() = Some(params);
        self.sync_shared_state_soon();
        self.configured.store(true, Ordering::SeqCst);
        self.tell(|h| h.applied(&Applied::Empty { ok: true }));
        Ok(())
    }

    fn empty_params(&self, settings: &store::Settings) -> Option<Value> {
        let path = self.store.locked().dir.join("empty.yaml");
        std::fs::write(&path, "").ok()?;
        let mut params = json!({
            "profile": crate::profile_ref(&path),
            "overlay": profile::overlay(&Value::Null, store::mode_name(settings.mode), settings),
            "selection": {},
            "options": profile::options(settings, http_capture::capturing(&settings.mitm)),
        });
        params["host"] = profile::host_settings(&settings.general);
        Some(params)
    }

    /// `sharedStateProvider` before any profile: a quick start runs an empty config.
    pub(crate) fn empty_setup(&self) -> Option<Value> {
        let settings = self.store.locked().state.settings.clone();
        self.empty_params(&settings)
    }

    // ------------------------------------------------------------ quick start

    /// Quick starts read what was saved last, so it follows every change, running or not.
    pub(crate) fn sync_shared_state_soon(&self) {
        if !self.is_applier() {
            self.tell(|h| h.sync_wanted());
            return;
        }
        self.debounce("shared", Duration::from_secs(1), |engine| {
            engine.tell(|h| h.shared_state_due());
            let no_profile = engine.store.locked().active().is_none();
            let last = engine.last_apply.locked().clone();
            let setup = match last {
                None if no_profile => engine.empty_setup(),
                setup => setup,
            };
            if let (Some(setup), Ok(bridge)) = (setup, engine.bridge()) {
                engine.sync_shared_state(&bridge, setup);
            }
        });
    }

    pub(crate) fn sync_shared_state(&self, bridge: &Bridge, setup: Value) {
        let (name, settings) = {
            let store = self.store.locked();
            let name = store
                .active()
                .map_or("SeasonCat".into(), |p| p.name.clone());
            (name, store.state.settings.clone())
        };
        let state = profile::shared_state(&name, &settings, &self.module_network(), setup);
        // `needSyncSharedState`: only a changed state is sent (and persisted by Kotlin).
        if self.synced_state.locked().as_ref() == Some(&state) {
            return;
        }
        match bridge.shell("vpn.sync", state.clone(), CALL) {
            Ok(_) => *self.synced_state.locked() = Some(state),
            Err(e) => self.tell(|h| h.toast(e)),
        }
    }
}

/// When the file last changed, in seconds since the epoch.
pub(crate) fn modified_secs(path: &Path) -> Option<u64> {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn applied_outcomes_survive_the_wire() {
        for outcome in [
            Applied::Kept { id: "1".into() },
            Applied::Full { id: "2".into() },
            Applied::Rejected,
            Applied::Empty { ok: true },
            Applied::Empty { ok: false },
        ] {
            assert_eq!(Applied::from_json(&outcome.to_json()), Some(outcome));
        }
    }

    #[test]
    fn prepare_downloads_only_a_missing_remote_text() {
        let remote = RuleSet {
            url: "https://example.com/a.yaml".into(),
            ..RuleSet::default()
        };
        assert!(prepare_downloads(&remote, false));
        assert!(!prepare_downloads(&remote, true));
        assert!(!prepare_downloads(&RuleSet::default(), false));
    }
}
