//! `confineProviders` (FlClash rs: lib/common/task.dart): every profile keeps its provider
//! files under `profiles/providers/<id>`, so two profiles naming the same path or URL do not
//! overwrite each other and `profile.clearEffect` can drop them with the profile.

use serde_json::Value;

const PROXIES: &str = "proxies";
const RULES: &str = "rules";

#[derive(Debug, PartialEq, Eq)]
pub struct Move {
    pub from: String,
    pub to: String,
}

/// `getProvidersFilePathInner`: relative to the Core's home, as the Core confines it.
pub fn file_path(profile_id: i64, kind: &str, key: &str) -> String {
    format!(
        "profiles/providers/{profile_id}/{kind}/{}",
        md5_hex(key.as_bytes())
    )
}

/// Also lists, for providers with a URL, the file the Core kept before, to carry over.
pub fn confine(config: &mut Value, profile_id: i64) -> Vec<Move> {
    let mut moves = Vec::new();
    for (section, kind) in [("proxy-providers", PROXIES), ("rule-providers", RULES)] {
        let Some(providers) = config.get_mut(section).and_then(Value::as_object_mut) else {
            continue;
        };
        for (name, provider) in providers.iter_mut() {
            let Some(p) = provider.as_object_mut() else {
                continue;
            };
            if p.get("type").and_then(Value::as_str) == Some("inline") {
                continue;
            }
            let url = p
                .get("url")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let path = if url.is_empty() {
                file_path(profile_id, kind, &format!("{section}/{name}"))
            } else {
                file_path(profile_id, kind, &format!("{name}@{url}"))
            };
            if !url.is_empty() {
                let old = p.get("path").and_then(Value::as_str).unwrap_or("");
                if let Some(from) = legacy_path(kind, old, &url) {
                    moves.push(Move {
                        from,
                        to: path.clone(),
                    });
                }
            }
            p.insert("path".into(), path.into());
        }
    }
    moves
}

/// Where the Core wrote an http provider before: its own `path`, else `<kind>/md5(url)`.
fn legacy_path(kind: &str, path: &str, url: &str) -> Option<String> {
    if path.is_empty() {
        return Some(format!("{kind}/{}", md5_hex(url.as_bytes())));
    }
    let p = path.trim_start_matches("./");
    let inside = !p.starts_with('/')
        && !p.contains('\\')
        && !p.split('/').any(|c| c == ".." || c.is_empty());
    inside.then(|| p.to_string())
}

/// `_migrateLegacyProviderFile`: the old file is copied, not moved, as another profile may
/// still name the same path; nothing is overwritten.
pub fn migrate(home: &std::path::Path, moves: &[Move]) {
    for m in moves {
        let (from, to) = (home.join(&m.from), home.join(&m.to));
        if from == to || to.exists() || !from.is_file() {
            continue;
        }
        if let Some(dir) = to.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::copy(&from, &to);
    }
}

/// RFC 1321.
pub fn md5_hex(data: &[u8]) -> String {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5,
        9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10,
        15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    let k: Vec<u32> = (0..64)
        .map(|i| ((i as f64 + 1.0).sin().abs() * 4294967296.0) as u32)
        .collect();
    let mut msg = data.to_vec();
    let bits = (data.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bits.to_le_bytes());
    let mut h: [u32; 4] = [0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476];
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
        h = [
            h[0].wrapping_add(a),
            h[1].wrapping_add(b),
            h[2].wrapping_add(c),
            h[3].wrapping_add(d),
        ];
    }
    h.iter()
        .flat_map(|v| v.to_le_bytes())
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn md5_matches_the_reference_vectors() {
        assert_eq!(md5_hex(b""), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(md5_hex(b"abc"), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(
            md5_hex(
                b"12345678901234567890123456789012345678901234567890123456789012345678901234567890"
            ),
            "57edf4a22be3c955ac49da2e2107b67a"
        );
    }

    #[test]
    fn providers_get_paths_of_their_profile() {
        let mut c = json!({
            "proxy-providers": {
                "a": {"type": "http", "url": "https://s/1"},
                "b": {"type": "http", "url": "https://s/1", "path": "./b.yaml"},
                "f": {"type": "file", "path": "/etc/passwd"},
                "i": {"type": "inline", "payload": []},
            },
            "rule-providers": {"r": {"type": "http", "url": "https://r/x", "path": "../up"}},
        });
        let moves = confine(&mut c, 7);
        let pp = &c["proxy-providers"];
        assert_eq!(pp["a"]["path"], file_path(7, "proxies", "a@https://s/1"));
        assert_eq!(pp["b"]["path"], file_path(7, "proxies", "b@https://s/1"));
        assert_ne!(pp["a"]["path"], pp["b"]["path"]);
        assert_eq!(
            pp["f"]["path"],
            file_path(7, "proxies", "proxy-providers/f")
        );
        assert!(pp["i"].get("path").is_none());
        assert!(c["rule-providers"]["r"]["path"]
            .as_str()
            .unwrap()
            .starts_with("profiles/providers/7/rules/"));
        assert_eq!(
            moves,
            vec![
                Move {
                    from: format!("proxies/{}", md5_hex(b"https://s/1")),
                    to: file_path(7, "proxies", "a@https://s/1"),
                },
                Move {
                    from: "b.yaml".into(),
                    to: file_path(7, "proxies", "b@https://s/1"),
                },
            ]
        );
        assert_ne!(file_path(7, "proxies", "k"), file_path(8, "proxies", "k"));
    }

    #[test]
    fn a_kept_file_is_copied_once_and_never_overwritten() {
        let home = std::env::temp_dir().join(format!("lc-provider-paths-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(home.join("proxies")).unwrap();
        std::fs::write(home.join("proxies/old"), "old").unwrap();
        let m = [Move {
            from: "proxies/old".into(),
            to: "profiles/providers/1/proxies/new".into(),
        }];
        migrate(&home, &m);
        let to = home.join("profiles/providers/1/proxies/new");
        assert_eq!(std::fs::read_to_string(&to).unwrap(), "old");
        assert!(home.join("proxies/old").exists());
        std::fs::write(&to, "fresh").unwrap();
        migrate(&home, &m);
        assert_eq!(std::fs::read_to_string(&to).unwrap(), "fresh");
        let _ = std::fs::remove_dir_all(&home);
    }
}
