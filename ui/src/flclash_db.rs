//! The `database.sqlite` a FlClash backup carries, read into this app's rows. FlClash:
//! lib/database, lib/common/backup.dart (`readBackupArchive`).

use rusqlite::types::ValueRef;
use rusqlite::{Connection, MAIN_DB};
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;

/// `Database.schemaVersion`.
pub const SCHEMA_VERSION: i64 = 26;
pub const PROFILE_PREFIX: &str = "flclash-";

/// The rows in this app's shapes; a profile's id gains [PROFILE_PREFIX] everywhere it is named.
#[derive(Debug, Default)]
pub struct Tables {
    pub profiles: Vec<Value>,
    pub scripts: Vec<Value>,
    pub added_rules: Vec<Value>,
    pub profile_rules: Vec<Value>,
    pub disabled_rules: Vec<Value>,
    pub proxy_groups: Vec<Value>,
    pub rule_sets: Vec<Value>,
    /// A local set's file name in the archive (`ClashProvider.fileName`) with this app's.
    pub rule_set_files: Vec<(String, String)>,
    pub custom_proxies: Vec<Value>,
    pub proxy_dialers: Vec<Value>,
    pub mitm_modules: Vec<Value>,
}

type Row = Map<String, Value>;

fn open(bytes: &[u8]) -> Result<Connection, String> {
    let mut data = bytes.to_vec();
    if data.len() > 19 && data.starts_with(b"SQLite format 3\0") && data[18] == 2 {
        data[18] = 1;
        data[19] = 1;
    }
    let mut conn = Connection::open_in_memory().map_err(|e| e.to_string())?;
    let len = data.len();
    conn.deserialize_read_exact(MAIN_DB, &data[..], len, true)
        .map_err(|e| e.to_string())?;
    Ok(conn)
}

fn columns(conn: &Connection, table: &str) -> BTreeSet<String> {
    let Ok(mut stmt) = conn.prepare(&format!("PRAGMA table_info(\"{table}\")")) else {
        return BTreeSet::new();
    };
    stmt.query_map([], |r| r.get::<_, String>(1))
        .map(|rows| rows.flatten().collect())
        .unwrap_or_default()
}

/// Every row of `table` by column name, in `order` with those without one last.
fn rows(conn: &Connection, table: &str) -> Result<Vec<Row>, String> {
    let cols = columns(conn, table);
    if cols.is_empty() {
        return Ok(Vec::new());
    }
    let order = if cols.contains("order") {
        "ORDER BY \"order\" IS NULL, \"order\", rowid"
    } else {
        "ORDER BY rowid"
    };
    let sql = format!("SELECT * FROM \"{table}\" {order}");
    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let names: Vec<String> = stmt.column_names().into_iter().map(String::from).collect();
    let mut query = stmt.query([]).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    while let Some(r) = query.next().map_err(|e| e.to_string())? {
        let mut row = Row::new();
        for (i, name) in names.iter().enumerate() {
            let value = match r.get_ref(i).map_err(|e| e.to_string())? {
                ValueRef::Null | ValueRef::Blob(_) => Value::Null,
                ValueRef::Integer(n) => n.into(),
                ValueRef::Real(f) => f.into(),
                ValueRef::Text(t) => String::from_utf8_lossy(t).into_owned().into(),
            };
            row.insert(name.clone(), value);
        }
        out.push(row);
    }
    Ok(out)
}

fn text(row: &Row, key: &str) -> String {
    row.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn opt_text(row: &Row, key: &str) -> Option<String> {
    row.get(key).and_then(Value::as_str).map(str::to_string)
}

fn int(row: &Row, key: &str) -> Option<i64> {
    row.get(key).and_then(Value::as_i64)
}

fn flag(row: &Row, key: &str, default: bool) -> bool {
    int(row, key).map_or(default, |n| n != 0)
}

fn id(row: &Row, key: &str) -> Option<u64> {
    int(row, key).and_then(|n| u64::try_from(n).ok())
}

/// A column a `TypeConverter` keeps as JSON text.
fn json_col(row: &Row, key: &str) -> Value {
    row.get(key)
        .and_then(Value::as_str)
        .and_then(|t| serde_json::from_str(t).ok())
        .unwrap_or(Value::Null)
}

fn object(v: Value) -> Value {
    if v.is_object() {
        v
    } else {
        json!({})
    }
}

fn list(v: Value) -> Value {
    if v.is_array() {
        v
    } else {
        json!([])
    }
}

/// Drift keeps a `DateTime` as Unix seconds.
fn seconds(row: &Row, key: &str) -> u64 {
    int(row, key).map_or(0, |n| n.max(0) as u64)
}

pub fn profile_id(id: impl std::fmt::Display) -> String {
    format!("{PROFILE_PREFIX}{id}")
}

fn get_path<'a>(v: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('.').try_fold(v, |v, p| v.get(p))
}

/// `ProfileOverrides`: each section with its `*-override-keys`, as `OverrideState` keeps it.
pub fn overrides(v: &Value) -> Value {
    let section = |name: &str| {
        let keys: Vec<String> = v
            .get(format!("{name}-override-keys"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|k| k.as_str().map(str::to_string))
            .collect();
        let body = v.get(name).cloned().unwrap_or(Value::Null);
        let model: Map<String, Value> = keys
            .iter()
            .filter_map(|k| Some((k.clone(), get_path(&body, k)?.clone())))
            .collect();
        json!({"keys": keys, "model": model})
    };
    json!({
        "dns": section("dns"),
        "ntp": section("ntp"),
        "sniffer": section("sniffer"),
        "tun": section("tun"),
        "proxy_providers": object(v.get("proxy-providers").cloned().unwrap_or_default()),
    })
}

fn profile(row: &Row) -> Option<(i64, Value)> {
    let raw = int(row, "id")?;
    let url = text(row, "url");
    let kind = opt_text(row, "type")
        .unwrap_or_else(|| if url.is_empty() { "file" } else { "url" }.to_string());
    let scripted = opt_text(row, "extend_type").is_none_or(|t| t == "script");
    let script = int(row, "script_id")
        .filter(|_| scripted && kind != "custom")
        .map(|n| n.to_string());
    let minutes = int(row, "auto_update_duration_millis")
        .map_or(crate::store::DEFAULT_UPDATE_MINUTES, |ms| {
            (ms.max(0) as u64 / 60_000).max(1)
        });
    let sub = json_col(row, "subscription_info");
    Some((
        raw,
        json!({
            "id": profile_id(raw),
            "name": text(row, "label"),
            "url": url,
            "kind": kind,
            "updated": seconds(row, "last_update_date"),
            "auto_update": flag(row, "auto_update", true),
            "interval_minutes": minutes,
            "age_key": text(row, "age_secret_key"),
            "subscription": sub.is_object().then_some(sub),
            "selection": object(json_col(row, "selected_map")),
            "overrides": overrides(&json_col(row, "overrides")),
            "exit_targets": object(json_col(row, "exit_targets")),
            "script_id": script,
            "current_group": opt_text(row, "current_group_name"),
            "unfold": list(json_col(row, "unfold_set")),
        }),
    ))
}

const V17_GROUP_OPTIONS: [(&str, &str); 14] = [
    ("url", "url"),
    ("interval", "interval"),
    ("timeout", "timeout"),
    ("max_failed_times", "max-failed-times"),
    ("filter", "filter"),
    ("exclude_filter", "exclude-filter"),
    ("exclude_type", "exclude-type"),
    ("expected_status", "expected-status"),
    ("tolerance", "tolerance"),
    ("strategy", "strategy"),
    ("hash_key", "hash-key"),
    ("default_selected", "default-selected"),
    ("empty_fallback", "empty-fallback"),
    ("icon", "icon"),
];

const V17_GROUP_FLAGS: [(&str, &str); 6] = [
    ("lazy", "lazy"),
    ("disable_u_d_p", "disable-udp"),
    ("include_all", "include-all"),
    ("include_all_proxies", "include-all-proxies"),
    ("include_all_providers", "include-all-providers"),
    ("hidden", "hidden"),
];

/// `toProxyGroup`: the columns over the options kept in `definition`.
fn group_definition(row: &Row) -> Value {
    let mut def = match json_col(row, "definition") {
        Value::Object(o) => o,
        _ => Map::new(),
    };
    for (column, key) in V17_GROUP_OPTIONS {
        if let Some(v) = row.get(column).filter(|v| !v.is_null()) {
            def.entry(key).or_insert_with(|| v.clone());
        }
    }
    for (column, key) in V17_GROUP_FLAGS {
        if let Some(n) = int(row, column) {
            def.entry(key).or_insert((n != 0).into());
        }
    }
    def.insert("name".into(), text(row, "name").into());
    def.insert("type".into(), text(row, "type").into());
    for key in ["proxies", "use"] {
        match json_col(row, key) {
            Value::Array(a) => {
                def.insert(key.into(), Value::Array(a));
            }
            _ => {
                def.remove(key);
            }
        }
    }
    Value::Object(def)
}

/// `RuleAction.name` to the rule keyword.
fn action(name: &str) -> String {
    name.replace('_', "-")
}

pub fn read(bytes: &[u8]) -> Result<Tables, String> {
    let conn = open(bytes)?;
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    if version > SCHEMA_VERSION {
        return Err("备份来自更新的版本".into());
    }
    let mut t = Tables::default();
    let mut profiles = BTreeSet::new();
    for row in rows(&conn, "profiles")? {
        if let Some((raw, p)) = profile(&row) {
            profiles.insert(raw);
            t.profiles.push(p);
        }
    }
    let owned = |row: &Row| int(row, "profile_id").filter(|p| profiles.contains(p));
    for row in rows(&conn, "scripts")? {
        let Some(n) = int(&row, "id") else {
            continue;
        };
        t.scripts.push(json!({
            "id": n.to_string(),
            "label": text(&row, "label"),
            "url": opt_text(&row, "url").filter(|u| !u.is_empty()),
            "updated": seconds(&row, "last_update_time") * 1000,
        }));
    }
    let mut rule_ids = BTreeSet::new();
    for row in rows(&conn, "rules")? {
        let Some(rule) = id(&row, "id") else {
            continue;
        };
        let Some(name) = opt_text(&row, "rule_action") else {
            if let Some(line) = opt_text(&row, "value") {
                rule_ids.insert(rule);
                t.added_rules.push(json!(crate::rules::parse(&line, rule)));
            }
            continue;
        };
        let content = text(&row, "content");
        let target = text(&row, "rule_target");
        let (no_resolve, src) = (flag(&row, "no_resolve", false), flag(&row, "src", false));
        let custom_exit = flag(&row, "custom_exit", false);
        match int(&row, "profile_id") {
            None => t.added_rules.push(json!({
                "id": rule, "action": action(&name), "content": content, "target": target,
                "no_resolve": no_resolve, "src": src, "custom_exit": custom_exit,
            })),
            Some(_) => {
                let Some(owner) = owned(&row) else {
                    continue;
                };
                t.profile_rules.push(json!({
                    "id": rule, "profile_id": profile_id(owner), "action": action(&name),
                    "content": content, "target": target,
                    "rule_provider": text(&row, "rule_provider"),
                    "sub_rule": text(&row, "sub_rule"),
                    "no_resolve": no_resolve, "src": src,
                    "order": opt_text(&row, "order"), "custom_exit": custom_exit,
                }));
            }
        }
        rule_ids.insert(rule);
    }
    for row in rows(&conn, "disabled_rules")? {
        match (owned(&row), id(&row, "rule_id")) {
            (Some(owner), Some(rule)) if rule_ids.contains(&rule) => t
                .disabled_rules
                .push(json!({"profile_id": profile_id(owner), "rule_id": rule})),
            _ => {}
        }
    }
    for row in rows(&conn, "proxy_groups")? {
        if let (Some(group), Some(owner)) = (id(&row, "id"), owned(&row)) {
            t.proxy_groups.push(json!({
                "id": group,
                "profile_id": profile_id(owner),
                "definition": group_definition(&row),
                "order": opt_text(&row, "order"),
            }));
        }
    }
    for row in rows(&conn, "clash_providers")? {
        let rule_kind = opt_text(&row, "kind").is_none_or(|k| k == "rule");
        let Some(n) = int(&row, "id").filter(|_| rule_kind) else {
            continue;
        };
        let set = crate::rule_sets::RuleSet {
            id: n.to_string(),
            label: text(&row, "label"),
            url: text(&row, "url"),
            behavior: opt_text(&row, "behavior").unwrap_or_else(|| "classical".into()),
            format: opt_text(&row, "format").unwrap_or_else(|| "yaml".into()),
        };
        if !set.is_remote() {
            let theirs = crate::update::hex(&md5(format!("{n}@{}", set.url).as_bytes()));
            t.rule_set_files.push((theirs, set.file_name()));
        }
        t.rule_sets.push(json!(set));
    }
    let mut proxies = BTreeSet::new();
    for row in rows(&conn, "custom_proxies")? {
        let Some(n) = int(&row, "id") else {
            continue;
        };
        proxies.insert(n);
        t.custom_proxies.push(json!({
            "id": n.to_string(),
            "definition": object(json_col(&row, "definition")),
            "empty_options": list(json_col(&row, "empty_options")),
        }));
    }
    for row in rows(&conn, "proxy_dialers")? {
        let proxy = int(&row, "proxy_id").filter(|p| proxies.contains(p));
        if let (Some(owner), Some(proxy)) = (owned(&row), proxy) {
            t.proxy_dialers.push(json!({
                "profile_id": profile_id(owner),
                "proxy_id": proxy.to_string(),
                "target": text(&row, "target"),
            }));
        }
    }
    for row in rows(&conn, "mitm_modules")? {
        let Some(n) = int(&row, "id") else {
            continue;
        };
        t.mitm_modules.push(json!({
            "id": n.to_string(),
            "name": text(&row, "name"),
            "description": text(&row, "description"),
            "url": text(&row, "url"),
            "enabled": flag(&row, "enabled", true),
            "arguments": object(json_col(&row, "arguments")),
            "system": text(&row, "system"),
            "scripts": int(&row, "scripts").unwrap_or(0).max(0),
            "asks_consent": flag(&row, "asks_consent", false),
            "accepted": int(&row, "accepted").map(|a| a != 0),
            "updated": seconds(&row, "last_update_time"),
            "resources": object(json_col(&row, "resources")),
        }));
    }
    Ok(t)
}

/// MD5, for `ClashProvider.fileName` (`'$id@$url'.toMd5()`).
pub fn md5(input: &[u8]) -> [u8; 16] {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5,
        9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10,
        15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    let k: Vec<u32> = (0..64)
        .map(|i| ((i as f64 + 1.0).sin().abs() * 4_294_967_296.0) as u32)
        .collect();
    let mut msg = input.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend(((input.len() as u64).wrapping_mul(8)).to_le_bytes());
    let mut h: [u32; 4] = [0x6745_2301, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476];
    for chunk in msg.chunks(64) {
        let m: Vec<u32> = chunk
            .chunks(4)
            .map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]]))
            .collect();
        let [mut a, mut b, mut c, mut d] = h;
        for i in 0..64 {
            let (f, g) = match i / 16 {
                0 => ((b & c) | (!b & d), i),
                1 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                2 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), (7 * i) % 16),
            };
            let f = f.wrapping_add(a).wrapping_add(k[i]).wrapping_add(m[g]);
            a = d;
            d = c;
            c = b;
            b = b.wrapping_add(f.rotate_left(S[i]));
        }
        for (x, y) in h.iter_mut().zip([a, b, c, d]) {
            *x = x.wrapping_add(y);
        }
    }
    let mut out = [0u8; 16];
    for (i, w) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&w.to_le_bytes());
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    const SCHEMA: &str = r#"
        CREATE TABLE profiles (id INTEGER PRIMARY KEY, type TEXT NOT NULL, label TEXT NOT NULL,
            current_group_name TEXT, url TEXT NOT NULL, age_secret_key TEXT,
            last_update_date INTEGER, extend_type TEXT NOT NULL, script_id INTEGER,
            match_target TEXT, exit_targets TEXT, auto_update_duration_millis INTEGER NOT NULL,
            subscription_info TEXT, auto_update INTEGER NOT NULL, selected_map TEXT NOT NULL,
            unfold_set TEXT NOT NULL, "order" INTEGER, overrides TEXT);
        CREATE TABLE scripts (id INTEGER PRIMARY KEY, label TEXT NOT NULL,
            last_update_time INTEGER NOT NULL, url TEXT, "order" INTEGER);
        CREATE TABLE rules (id INTEGER PRIMARY KEY, profile_id INTEGER, rule_action TEXT NOT NULL,
            content TEXT, rule_target TEXT, rule_provider TEXT, sub_rule TEXT,
            no_resolve INTEGER NOT NULL DEFAULT 0, src INTEGER NOT NULL DEFAULT 0, "order" TEXT,
            custom_exit INTEGER NOT NULL DEFAULT 0);
        CREATE TABLE disabled_rules (profile_id INTEGER NOT NULL, rule_id INTEGER NOT NULL,
            PRIMARY KEY (profile_id, rule_id));
        CREATE TABLE proxy_groups (id INTEGER PRIMARY KEY, profile_id INTEGER NOT NULL,
            name TEXT NOT NULL, type TEXT NOT NULL, proxies TEXT, use TEXT,
            definition TEXT NOT NULL DEFAULT '{}', "order" TEXT);
        CREATE TABLE clash_providers (id INTEGER PRIMARY KEY, kind TEXT NOT NULL,
            label TEXT NOT NULL, url TEXT NOT NULL, behavior TEXT, format TEXT, "order" INTEGER);
        CREATE TABLE custom_proxies (id INTEGER PRIMARY KEY, definition TEXT NOT NULL,
            "order" TEXT, empty_options TEXT);
        CREATE TABLE proxy_dialers (profile_id INTEGER NOT NULL, proxy_id INTEGER NOT NULL,
            target TEXT NOT NULL, PRIMARY KEY (profile_id, proxy_id));
        CREATE TABLE mitm_modules (id INTEGER PRIMARY KEY, name TEXT NOT NULL,
            description TEXT NOT NULL DEFAULT '', url TEXT, enabled INTEGER NOT NULL DEFAULT 1,
            "order" INTEGER, arguments TEXT NOT NULL DEFAULT '{}',
            resources TEXT NOT NULL DEFAULT '{}', system TEXT, scripts INTEGER NOT NULL DEFAULT 0,
            asks_consent INTEGER NOT NULL DEFAULT 0, accepted INTEGER,
            last_update_time INTEGER NOT NULL);
    "#;

    const ROWS: &str = r#"
        INSERT INTO profiles VALUES (17, 'url', 'Sub', 'Proxy', 'https://sub.example/a', NULL,
            1700000000, 'script', 5, NULL, '{"MATCH":"Proxy"}', 43200000,
            '{"upload":1,"download":2,"total":30,"expire":1800000000}', 1,
            '{"Proxy":"HK"}', '["Proxy"]', 1,
            '{"dns":{"enable":true,"fallback-filter":{"geoip":false}},"dns-override-keys":["enable","fallback-filter.geoip"],"proxy-providers":{"p":{"interval":60}}}');
        INSERT INTO profiles VALUES (18, 'custom', 'Mine', NULL, '', NULL, NULL, 'standard',
            NULL, NULL, NULL, 86400000, NULL, 0, '{}', '[]', 0, NULL);
        INSERT INTO scripts VALUES (5, 'Tidy', 1700000001, NULL, 0);
        INSERT INTO rules VALUES (1, NULL, 'DOMAIN_SUFFIX', 'example.com', 'DIRECT', NULL, NULL,
            0, 0, 'a0', 0);
        INSERT INTO rules VALUES (2, 18, 'RULE_SET', NULL, 'Proxy', 'ads', NULL, 1, 0, 'a1', 0);
        INSERT INTO rules VALUES (3, 99, 'MATCH', NULL, 'DIRECT', NULL, NULL, 0, 0, 'a2', 0);
        INSERT INTO disabled_rules VALUES (17, 1);
        INSERT INTO disabled_rules VALUES (17, 3);
        INSERT INTO proxy_groups VALUES (40, 18, 'Proxy', 'select', '["DIRECT","n1"]', NULL,
            '{"icon":"https://i.example/p.png","hidden":true}', 'b');
        INSERT INTO proxy_groups VALUES (41, 99, 'Gone', 'select', NULL, NULL, '{}', 'c');
        INSERT INTO clash_providers VALUES (60, 'rule', 'ads', '', 'domain', 'text', 0);
        INSERT INTO clash_providers VALUES (61, 'rule', 'cn', 'https://r.example/cn.mrs',
            NULL, 'mrs', 1);
        INSERT INTO custom_proxies VALUES (70, '{"name":"n1","type":"ss"}', 'a', '["password"]');
        INSERT INTO proxy_dialers VALUES (18, 70, 'Proxy');
        INSERT INTO proxy_dialers VALUES (18, 71, 'Proxy');
        INSERT INTO mitm_modules VALUES (80, 'Mod', 'd', NULL, 0, 0, '{"a":"1"}', '{"x.js":"h.js"}',
            NULL, 2, 1, 0, 1700000002);
        PRAGMA user_version = 26;
    "#;

    /// A FlClash database as `VACUUM INTO` leaves it, WAL flag in the header included.
    pub(crate) fn fixture() -> Vec<u8> {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(SCHEMA).unwrap();
        conn.execute_batch(ROWS).unwrap();
        let mut bytes = conn.serialize(MAIN_DB).unwrap().to_vec();
        bytes[18] = 2;
        bytes[19] = 2;
        bytes
    }

    #[test]
    fn md5_matches_the_reference() {
        assert_eq!(
            crate::update::hex(&md5(b"")),
            "d41d8cd98f00b204e9800998ecf8427e"
        );
        assert_eq!(
            crate::update::hex(&md5(b"The quick brown fox jumps over the lazy dog")),
            "9e107d9d372bb6826bd81d3542a419d6"
        );
        assert_eq!(
            crate::update::hex(&md5(&[b'a'; 200])),
            "887f30b43b2867f4a9accceee7d16e6c"
        );
    }

    #[test]
    fn the_tables_come_over_in_this_apps_shapes() {
        let t = read(&fixture()).unwrap();
        assert_eq!(t.profiles.len(), 2);
        let sub = &t.profiles[0];
        assert_eq!(sub["id"], "flclash-17");
        assert_eq!(sub["name"], "Sub");
        assert_eq!(sub["url"], "https://sub.example/a");
        assert_eq!(sub["interval_minutes"], 720);
        assert_eq!(sub["updated"], 1_700_000_000);
        assert_eq!(sub["script_id"], "5");
        assert_eq!(sub["selection"]["Proxy"], "HK");
        assert_eq!(sub["exit_targets"]["MATCH"], "Proxy");
        assert_eq!(sub["subscription"]["total"], 30);
        assert_eq!(sub["unfold"], json!(["Proxy"]));
        assert_eq!(
            sub["overrides"]["dns"]["keys"],
            json!(["enable", "fallback-filter.geoip"])
        );
        assert_eq!(
            sub["overrides"]["dns"]["model"]["fallback-filter.geoip"],
            false
        );
        assert_eq!(sub["overrides"]["proxy_providers"]["p"]["interval"], 60);
        let custom = &t.profiles[1];
        assert_eq!(custom["kind"], "custom");
        assert_eq!(custom["auto_update"], false);
        assert!(custom["script_id"].is_null());
        assert_eq!(t.scripts[0]["id"], "5");
        assert_eq!(t.scripts[0]["updated"], 1_700_000_001_000u64);
        assert_eq!(t.added_rules.len(), 1);
        assert_eq!(t.added_rules[0]["action"], "DOMAIN-SUFFIX");
        assert_eq!(t.profile_rules.len(), 1);
        assert_eq!(t.profile_rules[0]["action"], "RULE-SET");
        assert_eq!(t.profile_rules[0]["rule_provider"], "ads");
        assert_eq!(t.profile_rules[0]["profile_id"], "flclash-18");
        assert_eq!(
            t.disabled_rules,
            [json!({"profile_id": "flclash-17", "rule_id": 1})]
        );
        assert_eq!(t.proxy_groups.len(), 1);
        let def = &t.proxy_groups[0]["definition"];
        assert_eq!(def["name"], "Proxy");
        assert_eq!(def["proxies"], json!(["DIRECT", "n1"]));
        assert_eq!(def["hidden"], true);
        assert!(def.get("use").is_none());
        assert_eq!(t.rule_sets.len(), 2);
        assert_eq!(t.rule_sets[0]["behavior"], "domain");
        assert_eq!(t.rule_sets[1]["behavior"], "classical");
        let local = crate::rule_sets::RuleSet {
            id: "60".into(),
            ..Default::default()
        };
        assert_eq!(
            t.rule_set_files,
            [(crate::update::hex(&md5(b"60@")), local.file_name())]
        );
        assert_eq!(t.custom_proxies[0]["empty_options"], json!(["password"]));
        assert_eq!(t.proxy_dialers.len(), 1);
        let m = &t.mitm_modules[0];
        assert_eq!(
            (m["enabled"].clone(), m["accepted"].clone()),
            (json!(false), json!(false))
        );
        assert_eq!(m["resources"]["x.js"], "h.js");
        assert_eq!(m["url"], "");
    }

    #[test]
    fn a_newer_schema_or_no_database_is_refused() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE profiles (id INTEGER); PRAGMA user_version = 27;")
            .unwrap();
        let bytes = conn.serialize(MAIN_DB).unwrap().to_vec();
        assert_eq!(read(&bytes).unwrap_err(), "备份来自更新的版本");
        assert!(read(b"SQLite format 3\0 but not really").is_err());
    }
}
