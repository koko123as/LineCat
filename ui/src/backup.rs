//! Backup and restore: the settings and profiles packed into one zip, kept on the device or
//! on a WebDAV server. FlClash: lib/views/backup_and_restore.dart,
//! lib/providers/actions/backup.dart, lib/common/dav_client.dart.
//!
//! FlClash's archive carries its database; this app keeps its state in `ui/state.json`, so
//! the archive holds that file and the profiles beside it. A FlClash archive's database is
//! read into the same state (`flclash_db`), its `config.json` onto the settings (`flclash_config`).

use crate::dav_auth::{cnonce, covers_whole, Challenge};
use crate::flclash_config;
use crate::flclash_db;
use crate::mitm;
use crate::panics::LockExt;
use crate::store::{Profile, State};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::io::Read;
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

/// `sideBySideName`: the folder the backup goes in on the server.
pub const DAV_ROOT: &str = "SeasonCat";
const FLCLASH_DAV_ROOTS: [&str; 2] = ["FlClash rs", "FlClash"];
const NOT_FOUND: &str = "HTTP 404";
/// `defaultDavFileName`.
pub const DAV_FILE_NAME: &str = "backup.zip";
const STATE_ENTRY: &str = "seasoncat.json";
const ARCHIVE_VERSION: i64 = 1;
const MAX_ARCHIVE_BYTES: u64 = 256 << 20;
const MODULES_DIR: &str = "modules";
pub const SCRIPTS_DIR: &str = "scripts";
pub const RULE_SETS_DIR: &str = "providers/rules";

/// `DAVProps`.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Dav {
    pub uri: String,
    pub user: String,
    #[serde(serialize_with = "hide_password", deserialize_with = "show_password")]
    pub password: String,
    pub file_name: String,
}

const PASSWORD_FORMAT: &str = "v1";
const PASSWORD_MASK: [u8; 16] = [
    0x9d, 0x42, 0xe7, 0x1b, 0x68, 0xb4, 0x35, 0xca, 0x7f, 0x20, 0xd1, 0x56, 0x83, 0xfa, 0x0c, 0xa9,
];

fn mask(bytes: &[u8], nonce: &[u8]) -> Vec<u8> {
    let masks = nonce.iter().zip(PASSWORD_MASK.iter()).map(|(n, m)| n ^ m);
    bytes
        .iter()
        .zip(masks.cycle())
        .map(|(b, m)| b ^ m)
        .collect()
}

fn base64_url(input: &[u8]) -> String {
    base64(input).replace('+', "-").replace('/', "_")
}

/// `_encodeDavPassword`: kept out of plain sight in the state file and the archive, not
/// secured against anyone who can read this code.
pub fn encode_password(password: &str) -> String {
    if password.is_empty() {
        return String::new();
    }
    let nonce = crate::dav_auth::random_bytes::<16>();
    let hidden = mask(password.as_bytes(), &nonce);
    format!(
        "{PASSWORD_FORMAT}.{}.{}",
        base64_url(&nonce),
        base64_url(&hidden)
    )
}

/// `_decodeDavPassword`: a value in another shape is a password saved before it was hidden.
pub fn decode_password(value: &str) -> String {
    let parts: Vec<&str> = value.split('.').collect();
    let [PASSWORD_FORMAT, nonce, hidden] = parts[..] else {
        return value.to_string();
    };
    match (unbase64(nonce), unbase64(hidden)) {
        (Some(nonce), Some(hidden)) if nonce.len() == PASSWORD_MASK.len() => {
            String::from_utf8(mask(&hidden, &nonce)).unwrap_or_default()
        }
        _ => String::new(),
    }
}

fn hide_password<S: serde::Serializer>(password: &str, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&encode_password(password))
}

fn show_password<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let value = Option::<String>::deserialize(d)?;
    Ok(decode_password(value.as_deref().unwrap_or_default()))
}

impl Default for Dav {
    fn default() -> Self {
        Dav {
            uri: String::new(),
            user: String::new(),
            password: String::new(),
            file_name: DAV_FILE_NAME.into(),
        }
    }
}

/// `RestoreOption`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestoreOption {
    OnlyProfiles,
    All,
}

// ---------------------------------------------------------------- zip

/// A zip of the given entries, each deflated.
pub fn zip(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
    use std::io::Write;
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data) in entries {
        let mut crc = flate2::Crc::new();
        crc.update(data);
        let mut enc =
            flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        let _ = enc.write_all(data);
        let packed = enc.finish().unwrap_or_default();
        let offset = out.len() as u32;
        let head = |sig: u32, central: bool| {
            let mut h = Vec::new();
            h.extend(sig.to_le_bytes());
            if central {
                h.extend(20u16.to_le_bytes());
            }
            h.extend(20u16.to_le_bytes());
            h.extend(0x0800u16.to_le_bytes()); // UTF-8 names
            h.extend(8u16.to_le_bytes());
            h.extend(0u16.to_le_bytes());
            h.extend(0x21u16.to_le_bytes());
            h.extend(crc.sum().to_le_bytes());
            h.extend((packed.len() as u32).to_le_bytes());
            h.extend((data.len() as u32).to_le_bytes());
            h.extend((name.len() as u16).to_le_bytes());
            h.extend(0u16.to_le_bytes());
            if central {
                h.extend([0u8; 10]);
                h.extend(offset.to_le_bytes());
            }
            h.extend(name.as_bytes());
            h
        };
        out.extend(head(0x0403_4b50, false));
        out.extend(&packed);
        central.extend(head(0x0201_4b50, true));
    }
    let at = out.len() as u32;
    let n = entries.len() as u16;
    out.extend(&central);
    out.extend(0x0605_4b50u32.to_le_bytes());
    out.extend([0u8; 4]);
    out.extend(n.to_le_bytes());
    out.extend(n.to_le_bytes());
    out.extend((central.len() as u32).to_le_bytes());
    out.extend(at.to_le_bytes());
    out.extend(0u16.to_le_bytes());
    out
}

fn u16_at(b: &[u8], i: usize) -> Option<usize> {
    Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?) as usize)
}

fn u32_at(b: &[u8], i: usize) -> Option<usize> {
    Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?) as usize)
}

/// The entries of a zip (stored or deflated); None when it is not one.
pub fn unzip(b: &[u8]) -> Option<Vec<(String, Vec<u8>)>> {
    let end = (0..=b.len().checked_sub(22)?)
        .rev()
        .find(|&i| b[i..i + 4] == 0x0605_4b50u32.to_le_bytes())?;
    let count = u16_at(b, end + 10)?;
    let mut at = u32_at(b, end + 16)?;
    let mut out = Vec::new();
    for _ in 0..count {
        if u32_at(b, at)? != 0x0201_4b50 {
            return None;
        }
        let method = u16_at(b, at + 10)?;
        let crc = u32_at(b, at + 16)? as u32;
        let packed = u32_at(b, at + 20)?;
        let size = u32_at(b, at + 24)?;
        let (nl, el, cl) = (
            u16_at(b, at + 28)?,
            u16_at(b, at + 30)?,
            u16_at(b, at + 32)?,
        );
        let local = u32_at(b, at + 42)?;
        let name = String::from_utf8_lossy(b.get(at + 46..at + 46 + nl)?).into_owned();
        at += 46 + nl + el + cl;
        if name.ends_with('/') {
            continue;
        }
        let start = local + 30 + u16_at(b, local + 26)? + u16_at(b, local + 28)?;
        let raw = b.get(start..start + packed)?;
        let data = match method {
            0 => raw.to_vec(),
            8 => {
                // The size is only the archive's word: reserve no more than the read is held to.
                let mut v = Vec::with_capacity(size.min(MAX_ARCHIVE_BYTES as usize));
                flate2::read::DeflateDecoder::new(raw)
                    .take(MAX_ARCHIVE_BYTES)
                    .read_to_end(&mut v)
                    .ok()?;
                v
            }
            _ => return None,
        };
        let mut sum = flate2::Crc::new();
        sum.update(&data);
        if sum.sum() != crc {
            return None;
        }
        out.push((name, data));
    }
    Some(out)
}

// ---------------------------------------------------------------- archive

#[derive(Serialize, Deserialize)]
struct Archive {
    version: i64,
    state: State,
}

/// `_createArchive` with `BackupEntries.of`: a remote rule set or module downloads again.
/// `state` is a copy taken under the store lock; the files are read without it.
pub fn create(dir: &Path, state: &State, core_home: &Path) -> Result<Vec<u8>, String> {
    let mitm_dir = core_home.join("mitm");
    let mut archive = Archive {
        version: ARCHIVE_VERSION,
        state: state.clone(),
    };
    archive.state.settings.tailscale.auth_key.clear();
    let mut entries = vec![(
        STATE_ENTRY.to_string(),
        serde_json::to_vec_pretty(&archive).map_err(|e| e.to_string())?,
    )];
    for p in &state.profiles {
        let path = dir.join("profiles").join(format!("{}.yaml", p.id));
        if let Ok(bytes) = std::fs::read(path) {
            entries.push((format!("profiles/{}.yaml", p.id), bytes));
        }
    }
    let settings = &state.settings;
    for sc in &settings.scripts {
        let path = dir.join(SCRIPTS_DIR).join(format!("{}.js", sc.id));
        if let Ok(bytes) = std::fs::read(path) {
            entries.push((format!("{SCRIPTS_DIR}/{}.js", sc.id), bytes));
        }
    }
    for r in settings.rule_sets.iter().filter(|r| !r.is_remote()) {
        let file = r.file_name();
        if let Ok(bytes) = std::fs::read(core_home.join(RULE_SETS_DIR).join(&file)) {
            entries.push((format!("{RULE_SETS_DIR}/{file}"), bytes));
        }
    }
    let local = settings.mitm_modules.iter().filter(|m| !m.is_remote());
    let mut attachments = BTreeSet::new();
    for m in local {
        let path = format!("{MODULES_DIR}/{}", m.file_name());
        if let Ok(bytes) = std::fs::read(mitm_dir.join(&path)) {
            entries.push((format!("mitm/{path}"), bytes));
        }
        attachments.extend(m.attachments().into_values());
    }
    for name in attachments
        .into_iter()
        .filter(|n| mitm::is_resource_name(n))
    {
        let path = format!("{}/{name}", mitm::RESOURCES_DIR);
        if let Ok(bytes) = std::fs::read(mitm_dir.join(&path)) {
            entries.push((format!("mitm/{path}"), bytes));
        }
    }
    Ok(zip(&entries))
}

/// What a restore brings back: the state it carried and its profile files by id.
pub struct Restored {
    pub state: State,
    pub files: Vec<(String, Vec<u8>)>,
    /// Module files and attachments by their path under the Core's `mitm` directory.
    pub mitm: Vec<(String, Vec<u8>)>,
    pub scripts: Vec<(String, Vec<u8>)>,
    pub rule_sets: Vec<(String, Vec<u8>)>,
    /// `unusableMixedPort`: the archive's mixed port, as written, when it was no port.
    pub mixed_port_reset: Option<String>,
    /// A FlClash archive's config, written over the current settings by an `All` restore.
    pub settings_patch: Option<flclash_config::Patch>,
}

fn reset_mixed_port(archive: &mut Value) -> Option<String> {
    reset_port(archive.pointer_mut("/state/settings/general/mixed_port")?)
}

fn reset_port(raw: &mut Value) -> Option<String> {
    let usable = raw.as_i64().is_some_and(|p| (1..=65535).contains(&p));
    if usable {
        return None;
    }
    let shown = raw.as_str().map_or_else(|| raw.to_string(), str::to_string);
    *raw = crate::store::General::default().mixed_port.into();
    Some(shown)
}

fn plain_name(name: &str) -> bool {
    !name.is_empty() && !name.contains(['/', '\\']) && name != "." && name != ".."
}

const FLCLASH_CONFIG: &str = "config.json";
const FLCLASH_DATABASE: &str = "database.sqlite";

/// What a FlClash archive makes here: the state, its entries renamed to this app's paths and
/// the scripts a version 0 config kept inline.
struct FlclashImport {
    archive: Value,
    settings: flclash_config::Patch,
    renames: Vec<(String, String)>,
    scripts: Vec<(String, Vec<u8>)>,
}

fn put_tables(state: &mut Value, t: flclash_db::Tables) {
    let settings = &mut state["settings"];
    settings["scripts"] = t.scripts.into();
    settings["added_rules"] = t.added_rules.into();
    settings["rule_sets"] = t.rule_sets.into();
    settings["custom_proxies"] = t.custom_proxies.into();
    settings["mitm_modules"] = t.mitm_modules.into();
    state["profiles"] = t.profiles.into();
    state["profile_rules"] = t.profile_rules.into();
    state["disabled_rules"] = t.disabled_rules.into();
    state["proxy_groups"] = t.proxy_groups.into();
    state["proxy_dialers"] = t.proxy_dialers.into();
}

/// A version 0 id, kept only when it can name a file.
fn legacy_id(v: Option<&Value>) -> Option<String> {
    let id = match v? {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => return None,
    };
    (plain_name(&id) && !id.contains('.')).then_some(id)
}

/// Rule ids for version 0's string ids, the same for the same archive.
fn legacy_rule_id(raw: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in raw.bytes() {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash & ((1 << 53) - 1)
}

/// Fresh numeric profile ids, in microseconds so none meets one `App::new_id` hands out.
fn new_profile_ids() -> impl FnMut() -> String {
    let mut next = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |d| d.as_micros() as u64);
    move || {
        next += 1;
        next.to_string()
    }
}

fn kept_profile_id(raw: &str) -> Option<String> {
    raw.parse::<i64>()
        .ok()
        .filter(|n| *n > 0)
        .map(|n| n.to_string())
}

/// `migrateLegacyConfig`: a version 0 config keeps its profiles, scripts and rules inline.
fn flclash_legacy(
    config: &Value,
    state: &mut Value,
) -> (Vec<(String, String)>, Vec<(String, Vec<u8>)>) {
    let items = |key: &str| -> Vec<Value> {
        config
            .get(key)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let mut raw_scripts = items("scripts");
    if raw_scripts.is_empty() {
        raw_scripts = config
            .pointer("/scriptProps/scripts")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
    }
    let mut scripts = Vec::new();
    let mut files = Vec::new();
    for s in &raw_scripts {
        let (Some(id), Some(content), Some(label)) = (
            legacy_id(s.get("id")),
            s.get("content").and_then(Value::as_str),
            s.get("label").and_then(Value::as_str),
        ) else {
            continue;
        };
        scripts.push(json!({"id": id, "label": label, "updated": crate::now_secs() * 1000}));
        files.push((id, content.as_bytes().to_vec()));
    }
    let mut added = Vec::new();
    for r in items("rules") {
        let Some(raw) = legacy_id(r.get("id")) else {
            continue;
        };
        let value = r.get("value").and_then(Value::as_str).unwrap_or_default();
        added.push(crate::rules::parse(value, legacy_rule_id(&raw)));
    }
    let (mut profiles, mut owned, mut disabled, mut ids) = (vec![], vec![], vec![], vec![]);
    let mut next_id = new_profile_ids();
    for p in items("profiles") {
        let Some(raw) = legacy_id(p.get("id")) else {
            continue;
        };
        let id = next_id();
        let url = p.get("url").and_then(Value::as_str).unwrap_or_default();
        let overwrite = p.get("overwrite").cloned().unwrap_or_default();
        let script = overwrite.get("type").and_then(Value::as_str) == Some("script");
        if let Some(standard) = overwrite.get("standardOverwrite") {
            for r in standard
                .get("addedRules")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let Some(rule_raw) = legacy_id(r.get("id")) else {
                    continue;
                };
                let value = r.get("value").and_then(Value::as_str).unwrap_or_default();
                let rule = crate::rules::parse(value, legacy_rule_id(&rule_raw));
                owned.push(json!({
                    "id": rule.id, "profile_id": id, "action": rule.action,
                    "content": if rule.action == "RULE-SET" { "" } else { rule.content.as_str() },
                    "rule_provider": if rule.action == "RULE-SET" { rule.content.as_str() } else { "" },
                    "target": if rule.action == "SUB-RULE" { "" } else { rule.target.as_str() },
                    "sub_rule": if rule.action == "SUB-RULE" { rule.target.as_str() } else { "" },
                    "no_resolve": rule.no_resolve, "src": rule.src,
                }));
            }
            let off = standard.get("disabledRuleIds").and_then(Value::as_array);
            for rule in off.into_iter().flatten().filter(|_| !script) {
                if let Some(rule) = legacy_id(Some(rule)) {
                    disabled.push(json!({"profile_id": id, "rule_id": legacy_rule_id(&rule)}));
                }
            }
        }
        if script {
            for rule in &added {
                disabled.push(json!({"profile_id": id, "rule_id": rule.id}));
            }
        }
        let script_id = overwrite
            .pointer("/scriptOverwrite/scriptId")
            .filter(|_| script)
            .and_then(|s| legacy_id(Some(s)));
        let micros = p.get("autoUpdateDuration").and_then(Value::as_i64);
        profiles.push(json!({
            "id": id,
            "name": p.get("label").and_then(Value::as_str).unwrap_or_default(),
            "url": url,
            "kind": if url.is_empty() { "file" } else { "url" },
            "auto_update": p.get("autoUpdate").and_then(Value::as_bool).unwrap_or(true),
            "interval_minutes": micros.map_or(crate::store::DEFAULT_UPDATE_MINUTES, |m| {
                (m.max(0) as u64 / 60_000_000).max(1)
            }),
            "selection": p.get("selectedMap").filter(|m| m.is_object()).cloned().unwrap_or_else(|| json!({})),
            "current_group": p.get("currentGroupName"),
            "unfold": p.get("unfoldSet").filter(|m| m.is_array()).cloned().unwrap_or_else(|| json!([])),
            "script_id": script_id,
        }));
        ids.push((raw, id));
    }
    state["profiles"] = profiles.into();
    state["profile_rules"] = owned.into();
    state["disabled_rules"] = disabled.into();
    state["settings"]["scripts"] = scripts.into();
    state["settings"]["added_rules"] = json!(added);
    (ids, files)
}

/// `readBackupArchive` for an archive FlClash made: its database read when it carries one,
/// else its profile files kept under their ids.
fn flclash_import(entries: &[(String, Vec<u8>)]) -> Result<FlclashImport, String> {
    let config = entries
        .iter()
        .find(|(n, _)| n == FLCLASH_CONFIG)
        .ok_or("无效备份文件")?;
    let config: Value = serde_json::from_slice(&config.1).map_err(|_| "无效备份文件")?;
    let version = config
        .get("version")
        .and_then(Value::as_i64)
        .ok_or("无效备份文件")?;
    let mut state = serde_json::to_value(State::default()).map_err(|e| e.to_string())?;
    let database = entries.iter().find(|(n, _)| n == FLCLASH_DATABASE);
    let mut renames = Vec::new();
    let mut scripts = Vec::new();
    let ids: Vec<(String, String)> = if version == 0 {
        let (ids, files) = flclash_legacy(&config, &mut state);
        scripts = files;
        ids
    } else if let Some((_, db)) = database {
        let tables = flclash_db::read(db)?;
        for (theirs, ours) in &tables.rule_set_files {
            renames.push((
                format!("{RULE_SETS_DIR}/{theirs}"),
                format!("{RULE_SETS_DIR}/{ours}"),
            ));
        }
        let ids = tables
            .profiles
            .iter()
            .filter_map(|p| p["id"].as_str())
            .map(|id| (id.to_string(), id.to_string()))
            .collect();
        put_tables(&mut state, tables);
        ids
    } else {
        let ids: Vec<(String, String)> = entries
            .iter()
            .filter_map(|(n, _)| n.strip_prefix("profiles/")?.strip_suffix(".yaml"))
            .filter(|id| id.bytes().all(|b| b.is_ascii_digit()))
            .filter_map(|id| Some((id.to_string(), kept_profile_id(id)?)))
            .collect();
        let profiles: Vec<Profile> = ids
            .iter()
            .map(|(raw, id)| Profile {
                id: id.clone(),
                name: format!("FlClash {raw}"),
                kind: "file".into(),
                auto_update: false,
                ..Default::default()
            })
            .collect();
        state["profiles"] = serde_json::to_value(profiles).map_err(|e| e.to_string())?;
        ids
    };
    for (raw, id) in &ids {
        renames.push((
            format!("profiles/{raw}.yaml"),
            format!("profiles/{id}.yaml"),
        ));
    }
    let current = match config.get("currentProfileId") {
        Some(Value::Number(n)) => Some(n.to_string()),
        Some(Value::String(s)) => Some(s.clone()),
        _ => None,
    };
    if let Some((_, id)) = current.and_then(|c| ids.iter().find(|(raw, _)| *raw == c)) {
        state["active"] = id.clone().into();
    }
    Ok(FlclashImport {
        archive: json!({ "version": ARCHIVE_VERSION, "state": state }),
        settings: flclash_config::settings_patch(&config),
        renames,
        scripts,
    })
}

/// `restoreTask`: the archive read back; the errors are `BackupFailure`'s messages.
pub fn read(bytes: &[u8]) -> Result<Restored, String> {
    let mut entries = unzip(bytes).ok_or("无效备份文件")?;
    let mut settings_patch = None;
    let mut json: Value = match entries.iter().find(|(n, _)| n == STATE_ENTRY) {
        Some(state) => serde_json::from_slice(&state.1).map_err(|_| "无效备份文件")?,
        None => {
            let import = flclash_import(&entries)?;
            let mut kept = Vec::new();
            for (name, data) in entries {
                if let Some((_, to)) = import.renames.iter().find(|(from, _)| *from == name) {
                    kept.push((to.clone(), data));
                } else if !name.starts_with("profiles/") && !name.starts_with(RULE_SETS_DIR) {
                    kept.push((name, data));
                }
            }
            for (id, content) in import.scripts {
                kept.push((format!("{SCRIPTS_DIR}/{id}.js"), content));
            }
            entries = kept;
            settings_patch = Some(import.settings);
            import.archive
        }
    };
    let mut mixed_port_reset = reset_mixed_port(&mut json);
    if let Some(patch) = settings_patch.as_mut() {
        let port = patch
            .iter_mut()
            .find(|(p, _)| *p == flclash_config::MIXED_PORT);
        mixed_port_reset = port.and_then(|(_, raw)| reset_port(raw));
    }
    let mut archive: Archive = serde_json::from_value(json).map_err(|_| "无效备份文件")?;
    archive.state.migrate();
    if archive.version > ARCHIVE_VERSION {
        return Err("备份来自更新的版本".into());
    }
    let mitm = entries
        .iter()
        .filter_map(|(n, d)| {
            let (dir, name) = n.strip_prefix("mitm/")?.split_once('/')?;
            let known = dir == MODULES_DIR || dir == mitm::RESOURCES_DIR;
            (known && mitm::is_resource_name(name)).then(|| (format!("{dir}/{name}"), d.clone()))
        })
        .collect();
    let in_dir = |dir: &str| -> Vec<(String, Vec<u8>)> {
        entries
            .iter()
            .filter_map(|(n, d)| {
                let name = n.strip_prefix(dir)?.strip_prefix('/')?;
                plain_name(name).then(|| (name.to_string(), d.clone()))
            })
            .collect()
    };
    let scripts = in_dir(SCRIPTS_DIR)
        .into_iter()
        .filter_map(|(n, d)| {
            let id = n.strip_suffix(".js")?;
            (!id.is_empty() && !id.contains('.')).then(|| (id.to_string(), d))
        })
        .collect();
    let rule_sets = in_dir(RULE_SETS_DIR);
    let files = entries
        .into_iter()
        .filter_map(|(n, d)| {
            let id = n.strip_prefix("profiles/")?.strip_suffix(".yaml")?;
            (!id.is_empty() && !id.contains(['/', '\\', '.'])).then(|| (id.to_string(), d))
        })
        .collect();
    Ok(Restored {
        state: archive.state,
        files,
        mitm,
        scripts,
        rule_sets,
        mixed_port_reset,
        settings_patch,
    })
}

/// `Database.restore`: `putAll` by id, or `setAll` on override.
fn merge<T, K: PartialEq>(here: &mut Vec<T>, backup: Vec<T>, over: bool, key: impl Fn(&T) -> K) {
    if over {
        *here = backup;
        return;
    }
    for item in backup {
        match here.iter_mut().find(|h| key(h) == key(&item)) {
            Some(h) => *h = item,
            None => here.push(item),
        }
    }
}

fn no_rows(s: &State) -> bool {
    let t = &s.settings;
    s.profiles.is_empty()
        && s.proxy_groups.is_empty()
        && s.profile_rules.is_empty()
        && s.proxy_dialers.is_empty()
        && s.disabled_rules.is_empty()
        && t.scripts.is_empty()
        && t.rule_sets.is_empty()
        && t.custom_proxies.is_empty()
        && t.mitm_modules.is_empty()
        && t.added_rules.is_empty()
}

/// `applyRestore`: FlClash's database rows join or replace under either option; `All` also
/// brings the config, keeping a missing WebDAV binding, an empty app list and icon sets.
pub fn apply_with(
    current: &mut State,
    restored: State,
    patch: Option<&flclash_config::Patch>,
    option: RestoreOption,
    override_all: bool,
) {
    // `Database.restore` leaves the rows alone when the backup carries none.
    let override_all = override_all && !no_rows(&restored);
    let mut settings = restored.settings;
    {
        let (here, backup) = (&mut current.settings, &mut settings);
        let over = override_all;
        merge(
            &mut here.scripts,
            std::mem::take(&mut backup.scripts),
            over,
            |s| s.id.clone(),
        );
        merge(
            &mut here.rule_sets,
            std::mem::take(&mut backup.rule_sets),
            over,
            |s| s.id.clone(),
        );
        let proxies = std::mem::take(&mut backup.custom_proxies);
        merge(&mut here.custom_proxies, proxies, over, |p| p.id.clone());
        let modules = std::mem::take(&mut backup.mitm_modules);
        merge(&mut here.mitm_modules, modules, over, |m| m.id.clone());
        merge(
            &mut here.added_rules,
            std::mem::take(&mut backup.added_rules),
            over,
            |r| r.id,
        );
    }
    let mut profiles = if override_all {
        Vec::new()
    } else {
        current.profiles.clone()
    };
    if override_all {
        current.proxy_groups.clear();
        current.profile_rules.clear();
        current.proxy_dialers.clear();
        current.disabled_rules.clear();
    }
    for p in &restored.profiles {
        crate::custom_profile::remove_profile(current, &p.id);
    }
    current.proxy_groups.extend(restored.proxy_groups);
    current.profile_rules.extend(restored.profile_rules);
    current.proxy_dialers.extend(restored.proxy_dialers);
    current.disabled_rules.extend(restored.disabled_rules);
    // The icon records ride along as FlClash's database does; the later use of a URL wins.
    for r in restored.icon_records {
        let newer = current
            .icon_records
            .iter()
            .find(|c| c.url == r.url)
            .is_none_or(|c| c.last_accessed_ms < r.last_accessed_ms);
        if newer {
            crate::icon_picker::put_record(&mut current.icon_records, &r.url, r.last_accessed_ms);
        }
    }
    for p in restored.profiles {
        match profiles.iter_mut().find(|q| q.id == p.id) {
            Some(q) => *q = p,
            None => profiles.push(p),
        }
    }
    current.profiles = profiles;
    // `currentProfileId` lives in the config, which only `All` brings.
    let switch = option == RestoreOption::All
        && restored
            .active
            .as_ref()
            .is_some_and(|a| current.profiles.iter().any(|p| &p.id == a));
    if switch || current.active.is_none() {
        current.active = restored.active.clone();
    }
    if current
        .active
        .as_ref()
        .is_some_and(|a| !current.profiles.iter().any(|p| &p.id == a))
    {
        current.active = current.profiles.first().map(|p| p.id.clone());
    }
    if option == RestoreOption::All {
        if let Some(patch) = patch {
            settings = flclash_config::apply(&current.settings, patch);
        }
        let kept = &current.settings;
        settings.scripts = kept.scripts.clone();
        settings.rule_sets = kept.rule_sets.clone();
        settings.custom_proxies = kept.custom_proxies.clone();
        settings.mitm_modules = kept.mitm_modules.clone();
        settings.added_rules = kept.added_rules.clone();
        settings.icon_sets = kept.icon_sets.clone();
        if settings.dav.is_none() {
            settings.dav = current.settings.dav.clone();
        }
        settings.tailscale.auth_key = kept.tailscale.auth_key.clone();
        let ac = &settings.access_control;
        if ac.accept_list.is_empty() && ac.reject_list.is_empty() {
            let keep = &current.settings.access_control;
            settings.access_control.accept_list = keep.accept_list.clone();
            settings.access_control.reject_list = keep.reject_list.clone();
        }
        current.settings = settings;
    }
}

// ---------------------------------------------------------------- WebDAV

/// Standard base64, for the Basic authorization.
pub fn base64(input: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in input.chunks(3) {
        let n = (c[0] as u32) << 16
            | (*c.get(1).unwrap_or(&0) as u32) << 8
            | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= c.len() {
                out.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Standard or url-safe alphabet, padding and whitespace ignored; None for any other byte or
/// for no bytes at all.
pub fn unbase64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in text.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            b' ' | b'\n' | b'\r' | b'\t' => continue,
            _ => return None,
        } as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    (!out.is_empty()).then_some(out)
}

/// `addressTip`: an http(s) address.
pub fn valid_uri(uri: &str) -> bool {
    let rest = uri
        .strip_prefix("https://")
        .or_else(|| uri.strip_prefix("http://"));
    rest.is_some_and(|r| !r.is_empty() && !r.starts_with('/'))
}

/// `DAVClient`: `<uri>/SeasonCat/<fileName>`.
pub struct DavClient {
    dav: Dav,
    agent: ureq::Agent,
    digest: Mutex<Option<(Challenge, u32)>>,
}

struct Answer {
    status: u16,
    body: Vec<u8>,
    location: Option<String>,
    challenges: Vec<String>,
    content_range: Option<String>,
}

const MAX_REDIRECTS: usize = 5;
/// `DAVTransport`'s Dio options: connect in 8 s, and no read or write stalls 60 s.
const DAV_CONNECT_TIMEOUT: Duration = Duration::from_secs(8);
const DAV_IDLE_TIMEOUT: Duration = Duration::from_secs(60);
const TOO_LARGE: &str = "备份文件超过 256 MB，无法读取";

/// A path segment as Dart's `Uri(pathSegments:)` writes it.
fn encode_segment(segment: &str) -> String {
    let mut out = String::new();
    for b in segment.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=:@".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn origin(url: &str) -> &str {
    let after = url.find("://").map_or(0, |i| i + 3);
    let end = url[after..].find('/').map_or(url.len(), |i| after + i);
    &url[..end]
}

/// A `Location` resolved against the URL it answered.
fn resolve(base: &str, location: &str) -> String {
    if location.contains("://") {
        location.to_string()
    } else if location.starts_with('/') {
        format!("{}{location}", origin(base))
    } else {
        let dir = base.rfind('/').map_or(base, |i| &base[..=i]);
        format!("{dir}{location}")
    }
}

fn request_path(url: &str) -> &str {
    let path = &url[origin(url).len()..];
    if path.is_empty() {
        "/"
    } else {
        path
    }
}

impl DavClient {
    pub fn new(dav: &Dav, check_certificate: bool) -> DavClient {
        let agent: ureq::Agent = crate::profile::app_agent(&dav.uri)
            .timeout_connect(Some(DAV_CONNECT_TIMEOUT))
            .timeout_per_read(Some(DAV_IDLE_TIMEOUT))
            .timeout_per_write(Some(DAV_IDLE_TIMEOUT))
            .http_status_as_error(false)
            .max_redirects(0)
            .allow_non_standard_methods(true)
            .tls_config(crate::store::tls_config_for(check_certificate))
            .build()
            .into();
        DavClient {
            dav: dav.clone(),
            agent,
            digest: Mutex::new(None),
        }
    }

    fn url(&self, path: &str) -> String {
        format!("{}{}", self.dav.uri.trim_end_matches('/'), path)
    }

    fn auth(&self, method: &str, url: &str) -> Option<String> {
        let (user, password) = (&self.dav.user, &self.dav.password);
        if user.is_empty() && password.is_empty() {
            return None;
        }
        let mut digest = self.digest.locked();
        Some(match digest.as_mut() {
            Some((challenge, count)) => {
                *count += 1;
                let path = request_path(url);
                challenge.authorize(user, password, method, path, *count, &cnonce())
            }
            None => format!("Basic {}", base64(format!("{user}:{password}").as_bytes())),
        })
    }

    fn run(&self, method: &str, url: &str, body: &[u8], creds: bool) -> Result<Answer, String> {
        let mut builder = ureq::http::Request::builder().method(method).uri(url);
        if let Some(auth) = creds.then(|| self.auth(method, url)).flatten() {
            builder = builder.header("Authorization", auth);
        }
        let request = builder.body(body.to_vec()).map_err(|e| e.to_string())?;
        let mut response = self.agent.run(request).map_err(|e| e.to_string())?;
        let headers = response.headers();
        let text = |v: &ureq::http::HeaderValue| v.to_str().ok().map(str::to_string);
        let location = headers.get("location").and_then(text);
        let content_range = headers.get("content-range").and_then(text);
        let challenges = headers
            .get_all("www-authenticate")
            .iter()
            .filter_map(text)
            .collect();
        let status = response.status().as_u16();
        let length = headers
            .get("content-length")
            .and_then(|v| v.to_str().ok()?.parse::<u64>().ok());
        let success = (200..300).contains(&status);
        if success && length.is_some_and(|n| n > MAX_ARCHIVE_BYTES) {
            return Err(TOO_LARGE.into());
        }
        let read = response
            .body_mut()
            .with_config()
            .limit(MAX_ARCHIVE_BYTES)
            .read_to_vec();
        let body = match read {
            Ok(body) => body,
            Err(ureq::Error::BodyExceedsLimit(_)) if success => return Err(TOO_LARGE.into()),
            Err(e) if success => return Err(e.to_string()),
            Err(_) => Vec::new(),
        };
        Ok(Answer {
            status,
            body,
            location,
            challenges,
            content_range,
        })
    }

    /// `_send`: redirects followed by hand so a PUT stays a PUT, credentials only to the
    /// server's own origin, and one retry when a 401 brings a Digest challenge.
    fn send(&self, method: &str, path: &str, body: Vec<u8>) -> Result<Answer, String> {
        let first = self.url(path);
        let mut url = first.clone();
        let mut redirects = 0;
        let mut retried = false;
        loop {
            let creds = origin(&url) == origin(&first);
            let answer = self.run(method, &url, &body, creds)?;
            if answer.status == 401 && !retried {
                let challenge = answer.challenges.iter().find_map(|c| Challenge::parse(c));
                if let Some(challenge) = challenge {
                    *self.digest.locked() = Some((challenge, 0));
                    retried = true;
                    continue;
                }
            }
            let redirect = matches!(answer.status, 301 | 302 | 303 | 307 | 308);
            let next = answer
                .location
                .as_deref()
                .filter(|l| redirect && !l.is_empty())
                .map(|l| resolve(&url, l));
            match next {
                Some(next) if redirects < MAX_REDIRECTS => {
                    url = next;
                    redirects += 1;
                }
                _ => return Ok(answer),
            }
        }
    }

    fn ok(&self, method: &str, path: &str, body: Vec<u8>) -> Result<Vec<u8>, String> {
        let answer = self.send(method, path, body)?;
        match answer.status {
            206 => {
                let range = answer.content_range.as_deref().unwrap_or_default();
                if covers_whole(range, answer.body.len()) {
                    Ok(answer.body)
                } else {
                    Err("HTTP 206".into())
                }
            }
            200..=299 => Ok(answer.body),
            code => Err(format!("HTTP {code}")),
        }
    }

    /// `ping`: OPTIONS on the root answers.
    pub fn ping(&self) -> bool {
        self.ok("OPTIONS", "/", Vec::new()).is_ok()
    }

    fn file(&self) -> String {
        self.file_in(DAV_ROOT)
    }

    fn file_in(&self, root: &str) -> String {
        format!(
            "/{}/{}",
            encode_segment(root),
            encode_segment(&self.dav.file_name)
        )
    }

    pub fn upload(&self, bytes: Vec<u8>) -> Result<(), String> {
        // 405: the folder is there already.
        let made = self
            .send("MKCOL", &format!("/{DAV_ROOT}/"), Vec::new())
            .map_err(|e| format!("创建备份目录失败：{e}"))?;
        if !matches!(made.status, 200 | 201 | 204 | 405) {
            return Err(format!("创建备份目录失败：HTTP {}", made.status));
        }
        self.ok("PUT", &self.file(), bytes).map(|_| ())
    }

    /// FlClash's own folders are read when ours has no backup; uploads stay in ours.
    pub fn download(&self) -> Result<Vec<u8>, String> {
        let mut result = self.ok("GET", &self.file(), Vec::new());
        for root in FLCLASH_DAV_ROOTS {
            if !matches!(&result, Err(e) if e == NOT_FOUND) {
                break;
            }
            result = self.ok("GET", &self.file_in(root), Vec::new());
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{Settings, Store};

    fn apply(current: &mut State, restored: State, option: RestoreOption, override_all: bool) {
        apply_with(current, restored, None, option, override_all);
    }

    #[test]
    fn zip_round_trips() {
        let entries = vec![
            ("a.json".to_string(), b"{\"x\":1}".to_vec()),
            (
                "profiles/p1.yaml".to_string(),
                "代理: 1\n".repeat(300).into_bytes(),
            ),
            ("empty".to_string(), Vec::new()),
        ];
        let z = zip(&entries);
        assert_eq!(unzip(&z).unwrap(), entries);
        assert!(unzip(b"not a zip at all, not at all").is_none());
        let mut bad = z.clone();
        bad[40] ^= 0xff;
        assert!(unzip(&bad).is_none() || unzip(&bad).unwrap() != entries);
    }

    #[test]
    fn a_flclash_archive_brings_its_profiles_and_settings() {
        let config = json!({
            "version": 1,
            "currentProfileId": 17,
            "davProps": {"uri": "https://d.example", "user": "u", "password": "p"},
            "patchClashConfig": {"mixed-port": 7893, "allow-lan": true, "mode": "global"},
        });
        let ours = crate::rule_sets::RuleSet {
            id: "60".into(),
            ..Default::default()
        }
        .file_name();
        let theirs = crate::dav_auth::md5_hex(b"60@");
        let bytes = zip(&[
            ("config.json".into(), config.to_string().into_bytes()),
            ("database.sqlite".into(), flclash_db::tests::fixture()),
            ("profiles/17.yaml".into(), b"proxies: []\n".to_vec()),
            (
                "scripts/5.js".into(),
                b"function main(c) { return c }".to_vec(),
            ),
            (
                format!("{RULE_SETS_DIR}/{theirs}"),
                b"example.org\n".to_vec(),
            ),
            ("mitm/modules/80.txt".into(), b"#!name=Mod".to_vec()),
        ]);
        let restored = read(&bytes).unwrap();
        let state = &restored.state;
        let ids: Vec<&str> = state.profiles.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, ["17", "18"]);
        assert_eq!(state.profiles[0].name, "Sub");
        assert_eq!(state.profiles[0].interval_minutes, 720);
        assert_eq!(state.profiles[0].script_id.as_deref(), Some("5"));
        assert!(state.profiles[1].is_custom());
        assert_eq!(state.active.as_deref(), Some("17"));
        assert_eq!(
            restored.files,
            [("17".to_string(), b"proxies: []\n".to_vec())]
        );
        assert_eq!(restored.scripts[0].0, "5");
        assert_eq!(restored.rule_sets, [(ours, b"example.org\n".to_vec())]);
        assert_eq!(restored.mitm[0].0, "modules/80.txt");
        assert_eq!(state.settings.added_rules[0].action, "DOMAIN-SUFFIX");
        assert_eq!(state.settings.custom_proxies[0].id, "70");
        assert_eq!(state.settings.mitm_modules[0].scripts, 2);
        assert_eq!(state.proxy_groups[0].name(), "Proxy");
        assert_eq!(state.proxy_dialers.len(), 1);
        assert_eq!(state.disabled_rules.len(), 1);
        let patch = restored.settings_patch.as_ref();
        assert!(patch.is_some());

        let mut here = State {
            profiles: vec![profile("p0", "zero"), profile("17", "old")],
            active: Some("p0".into()),
            ..Default::default()
        };
        here.settings.scripts = vec![crate::items::Script {
            id: "1".into(),
            ..Default::default()
        }];
        here.settings.hide_ip = true;
        apply_with(
            &mut here,
            state.clone(),
            patch,
            RestoreOption::OnlyProfiles,
            false,
        );
        let names: Vec<&str> = here.profiles.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["zero", "Sub", "Mine"]);
        assert_eq!(here.active.as_deref(), Some("p0"));
        assert_eq!(here.settings.scripts.len(), 2);
        assert_eq!(here.settings.general.mixed_port, 7890);
        apply_with(&mut here, state.clone(), patch, RestoreOption::All, true);
        assert_eq!(here.profiles.len(), 2);
        assert_eq!(here.settings.scripts.len(), 1);
        assert_eq!(here.active.as_deref(), Some("17"));
        let settings = &here.settings;
        assert_eq!(settings.general.mixed_port, 7893);
        assert!(settings.general.allow_lan && settings.hide_ip);
        assert_eq!(settings.mode, 1);
        assert_eq!(settings.dav.as_ref().unwrap().password, "p");
    }

    #[test]
    fn a_flclash_archive_without_a_database_keeps_its_files() {
        let config = json!({"version": 1, "currentProfileId": 17});
        let bytes = zip(&[
            ("config.json".into(), config.to_string().into_bytes()),
            ("profiles/17.yaml".into(), b"proxies: []\n".to_vec()),
        ]);
        let restored = read(&bytes).unwrap();
        assert_eq!(restored.state.profiles[0].id, "17");
        assert_eq!(restored.state.active.as_deref(), Some("17"));
        assert_eq!(restored.files[0].0, "17");
        let config = json!({"version": 1});
        let bytes = zip(&[
            ("config.json".into(), config.to_string().into_bytes()),
            (
                "database.sqlite".into(),
                b"SQLite format 3\0broken".to_vec(),
            ),
        ]);
        assert!(read(&bytes).is_err());
    }

    #[test]
    fn a_version_0_flclash_config_brings_its_inline_profiles() {
        let config = json!({
            "version": 0,
            "currentProfileId": "a1",
            "scripts": [{"id": "s1", "label": "S", "content": "main"}],
            "rules": [{"id": "r1", "value": "DOMAIN,x.com,DIRECT"}],
            "profiles": [{
                "id": "a1", "label": "Old", "url": "https://o.example",
                "autoUpdateDuration": 3_600_000_000i64, "selectedMap": {"G": "n"},
                "overwrite": {"type": "script", "scriptOverwrite": {"scriptId": "s1"}},
            }],
        });
        let bytes = zip(&[
            ("config.json".into(), config.to_string().into_bytes()),
            ("profiles/a1.yaml".into(), b"proxies: []\n".to_vec()),
        ]);
        let restored = read(&bytes).unwrap();
        let state = &restored.state;
        let id = state.profiles[0].id.clone();
        assert!(id.parse::<i64>().is_ok_and(|n| n > 0));
        assert_eq!(state.profiles[0].interval_minutes, 60);
        assert_eq!(state.profiles[0].script_id.as_deref(), Some("s1"));
        assert_eq!(state.profiles[0].selection["G"], "n");
        assert_eq!(state.active.as_deref(), Some(id.as_str()));
        assert_eq!(restored.files[0].0, id);
        assert_eq!(restored.scripts, [("s1".to_string(), b"main".to_vec())]);
        assert_eq!(state.settings.added_rules[0].content, "x.com");
        assert_eq!(state.disabled_rules.len(), 1);
    }

    #[test]
    fn an_empty_backup_replaces_nothing() {
        let mut here = State {
            profiles: vec![profile("p0", "zero")],
            active: Some("p0".into()),
            ..Default::default()
        };
        apply(&mut here, State::default(), RestoreOption::All, true);
        assert_eq!(here.profiles.len(), 1);
        assert_eq!(here.active.as_deref(), Some("p0"));
    }

    #[test]
    fn dav_file_names_are_encoded() {
        assert_eq!(encode_segment("backup.zip"), "backup.zip");
        assert_eq!(
            encode_segment("我的 备份#1?.zip"),
            "%E6%88%91%E7%9A%84%20%E5%A4%87%E4%BB%BD%231%3F.zip"
        );
    }

    #[test]
    fn dav_passwords_are_hidden_and_read_back() {
        let dav = Dav {
            password: "pässword".into(),
            ..Dav::default()
        };
        let json = serde_json::to_value(&dav).unwrap();
        let stored = json["password"].as_str().unwrap();
        assert!(stored.starts_with("v1.") && !stored.contains("pässword"));
        assert_eq!(serde_json::from_value::<Dav>(json).unwrap(), dav);
        assert_eq!(decode_password("plain"), "plain");
        assert_eq!(decode_password(""), "");
        assert_eq!(decode_password("v1.AAAA.AAAA"), "");
    }

    #[test]
    fn base64_and_uri() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"user:pass"), "dXNlcjpwYXNz");
        assert!(valid_uri("https://dav.example.com/remote.php"));
        assert!(valid_uri("http://10.0.0.2:5005"));
        assert!(!valid_uri("dav.example.com"));
        assert!(!valid_uri("https://"));
    }

    fn profile(id: &str, name: &str) -> Profile {
        Profile {
            id: id.into(),
            name: name.into(),
            ..Default::default()
        }
    }

    #[test]
    fn archive_reads_back_and_applies() {
        let dir = std::env::temp_dir().join(format!("sc-backup-{}", std::process::id()));
        let mut store = Store::open(&dir);
        store.state.profiles = vec![profile("p1", "one")];
        store.state.active = Some("p1".into());
        store.state.settings.general.mixed_port = 7999;
        store.state.settings.tailscale.enable = true;
        store.state.settings.tailscale.auth_key = "tskey-auth-x".into();
        std::fs::write(store.profile_path("p1"), b"proxies: []\n").unwrap();
        let mitm_dir = dir.join("mitm");
        std::fs::create_dir_all(mitm_dir.join("modules")).unwrap();
        std::fs::create_dir_all(mitm_dir.join("resources")).unwrap();
        let mut local = crate::mitm::MitmModule {
            id: "m1".into(),
            ..Default::default()
        };
        local.resources.insert("a.js".into(), "h.js".into());
        let remote = crate::mitm::MitmModule {
            id: "m2".into(),
            url: "https://x/m".into(),
            ..Default::default()
        };
        std::fs::write(mitm_dir.join("modules/m1.txt"), b"#!name=a").unwrap();
        std::fs::write(mitm_dir.join("modules/m2.txt"), b"#!name=b").unwrap();
        std::fs::write(mitm_dir.join("resources/h.js"), b"1").unwrap();
        store.state.settings.mitm_modules = vec![local, remote];
        let bytes = create(&store.dir, &store.state, &dir).unwrap();
        let restored = read(&bytes).unwrap();
        assert!(restored.state.settings.tailscale.enable);
        assert!(restored.state.settings.tailscale.auth_key.is_empty());
        assert_eq!(
            restored.mitm,
            [
                ("modules/m1.txt".to_string(), b"#!name=a".to_vec()),
                ("resources/h.js".to_string(), b"1".to_vec())
            ]
        );
        assert_eq!(
            restored.files,
            [("p1".to_string(), b"proxies: []\n".to_vec())]
        );

        let mut here = State {
            profiles: vec![profile("p0", "zero"), profile("p1", "old")],
            active: Some("p0".into()),
            ..Default::default()
        };
        here.settings.dav = Some(Dav {
            uri: "https://d".into(),
            ..Default::default()
        });
        here.settings.access_control.reject_list = vec!["com.a".into()];
        here.settings.tailscale.auth_key = "tskey-auth-here".into();
        apply(
            &mut here,
            restored.state.clone(),
            RestoreOption::OnlyProfiles,
            false,
        );
        assert_eq!(here.profiles.len(), 2);
        assert_eq!(here.profiles[1].name, "one");
        assert_eq!(here.active.as_deref(), Some("p0"));
        assert_eq!(
            here.settings.general.mixed_port,
            Settings::default().general.mixed_port
        );
        apply(&mut here, restored.state, RestoreOption::All, true);
        assert_eq!(here.profiles.len(), 1);
        assert_eq!(here.settings.general.mixed_port, 7999);
        assert_eq!(here.settings.dav.as_ref().unwrap().uri, "https://d");
        assert_eq!(here.settings.access_control.reject_list, ["com.a"]);
        assert!(here.settings.tailscale.enable);
        assert_eq!(here.settings.tailscale.auth_key, "tskey-auth-here");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(read(&zip(&[])).err().as_deref(), Some("无效备份文件"));
        let mut json = json!({"state": {"settings": {"general": {"mixed_port": 70000}}}});
        assert_eq!(reset_mixed_port(&mut json).as_deref(), Some("70000"));
        assert_eq!(json["state"]["settings"]["general"]["mixed_port"], 7890);
        assert_eq!(reset_mixed_port(&mut json), None);
    }

    #[test]
    fn icon_records_restore_with_the_later_use() {
        use crate::icon_picker::IconRecord;
        let rec = |url: &str, ms: u64| IconRecord {
            url: url.into(),
            last_accessed_ms: ms,
        };
        let mut here = State {
            icon_records: vec![rec("a", 5), rec("b", 9)],
            ..Default::default()
        };
        let backup = State {
            icon_records: vec![rec("a", 7), rec("b", 1), rec("c", 3)],
            ..Default::default()
        };
        apply(&mut here, backup, RestoreOption::OnlyProfiles, false);
        let mut got: Vec<(String, u64)> = here
            .icon_records
            .into_iter()
            .map(|r| (r.url, r.last_accessed_ms))
            .collect();
        got.sort();
        assert_eq!(got, [("a".into(), 7), ("b".into(), 9), ("c".into(), 3)]);
    }

    #[test]
    fn restored_profiles_bring_their_groups() {
        use crate::custom_profile::ProxyGroupRow;
        let row = |id: u64, profile: &str| ProxyGroupRow {
            id,
            profile_id: profile.into(),
            ..Default::default()
        };
        let mut here = State {
            profiles: vec![profile("p0", "zero"), profile("p1", "old")],
            proxy_groups: vec![row(1, "p0"), row(2, "p1")],
            ..Default::default()
        };
        let restored = State {
            profiles: vec![profile("p1", "one")],
            proxy_groups: vec![row(3, "p1")],
            ..Default::default()
        };
        apply(
            &mut here,
            restored.clone(),
            RestoreOption::OnlyProfiles,
            false,
        );
        let ids: Vec<u64> = here.proxy_groups.iter().map(|g| g.id).collect();
        assert_eq!(ids, [1, 3]);
        apply(&mut here, restored, RestoreOption::OnlyProfiles, true);
        let ids: Vec<u64> = here.proxy_groups.iter().map(|g| g.id).collect();
        assert_eq!(ids, [3]);
    }

    #[test]
    fn scripts_and_rule_sets_travel_and_merge() {
        use crate::items::Script;
        use crate::rule_sets::RuleSet;
        let dir = std::env::temp_dir().join(format!("sc-backup-rs-{}", std::process::id()));
        let mut store = Store::open(&dir);
        let script = |id: &str, label: &str| Script {
            id: id.into(),
            label: label.into(),
            ..Default::default()
        };
        let set = |id: &str, url: &str| RuleSet {
            id: id.into(),
            url: url.into(),
            ..Default::default()
        };
        store.state.settings.scripts = vec![script("s1", "new")];
        store.state.settings.rule_sets = vec![set("r1", ""), set("r2", "https://x/r")];
        std::fs::create_dir_all(store.dir.join(SCRIPTS_DIR)).unwrap();
        std::fs::create_dir_all(dir.join(RULE_SETS_DIR)).unwrap();
        std::fs::write(store.dir.join("scripts/s1.js"), b"main").unwrap();
        let local = set("r1", "").file_name();
        let remote = set("r2", "https://x/r").file_name();
        std::fs::write(dir.join(RULE_SETS_DIR).join(&local), b"a").unwrap();
        std::fs::write(dir.join(RULE_SETS_DIR).join(&remote), b"b").unwrap();
        let mut entries = unzip(&create(&store.dir, &store.state, &dir).unwrap()).unwrap();
        entries.push((format!("{RULE_SETS_DIR}/../x"), vec![]));
        let restored = read(&zip(&entries)).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(restored.scripts, [("s1".to_string(), b"main".to_vec())]);
        assert_eq!(restored.rule_sets, [(local, b"a".to_vec())]);

        let mut here = State::default();
        here.settings.scripts = vec![script("s0", "mine"), script("s1", "old")];
        here.settings.icon_sets = vec![Default::default()];
        let backup = restored.state;
        apply(
            &mut here,
            backup.clone(),
            RestoreOption::OnlyProfiles,
            false,
        );
        let labels: Vec<&str> = here
            .settings
            .scripts
            .iter()
            .map(|s| s.label.as_str())
            .collect();
        assert_eq!(labels, ["mine", "new"]);
        assert_eq!(here.settings.rule_sets.len(), 2);
        apply(&mut here, backup.clone(), RestoreOption::All, false);
        assert_eq!(here.settings.scripts.len(), 2);
        assert_eq!(here.settings.icon_sets.len(), 1);
        apply(&mut here, backup, RestoreOption::All, true);
        assert_eq!(here.settings.scripts.len(), 1);
    }
}
