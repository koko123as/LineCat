//! WebDAV Digest authentication (RFC 7616, MD5 only). FlClash: lib/common/webdav.dart.

use crate::update::hex;
use std::io::Read;

const S: [[u32; 4]; 4] = [
    [7, 12, 17, 22],
    [5, 9, 14, 20],
    [4, 11, 16, 23],
    [6, 10, 15, 21],
];

pub fn md5(input: &[u8]) -> [u8; 16] {
    let k: Vec<u32> = (0..64)
        .map(|i| ((i as f64 + 1.0).sin().abs() * 4294967296.0) as u32)
        .collect();
    let mut msg = input.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&((input.len() as u64).wrapping_mul(8)).to_le_bytes());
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
            b = b.wrapping_add(f.rotate_left(S[i / 16][i % 4]));
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
    }
    let mut out = [0u8; 16];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_le_bytes());
    }
    out
}

/// MD5 as lowercase hex; also `toMd5()` for the provider file names.
pub fn md5_hex(data: &[u8]) -> String {
    hex(&md5(data))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Challenge {
    pub realm: String,
    pub nonce: String,
    pub qop: Option<String>,
    pub opaque: Option<String>,
    pub algorithm: Option<String>,
}

fn params(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = text;
    loop {
        rest = rest.trim_start_matches(|c: char| c == ',' || c.is_whitespace());
        let Some(eq) = rest.find('=') else { break };
        let key = rest[..eq].trim().to_ascii_lowercase();
        rest = rest[eq + 1..].trim_start();
        let value;
        if let Some(quoted) = rest.strip_prefix('"') {
            let end = quoted.find('"').unwrap_or(quoted.len());
            value = quoted[..end].to_string();
            rest = quoted.get(end + 1..).unwrap_or("");
        } else {
            let end = rest
                .find(|c: char| c == ',' || c.is_whitespace())
                .unwrap_or(rest.len());
            value = rest[..end].to_string();
            rest = &rest[end..];
        }
        if !key.is_empty() && key.chars().all(|c| c.is_alphanumeric() || c == '_') {
            out.push((key, value));
        }
    }
    out
}

impl Challenge {
    /// A `WWW-Authenticate` line's Digest challenge; None for Basic, or for an algorithm other
    /// than MD5, where Basic at least has a chance.
    pub fn parse(header: &str) -> Option<Challenge> {
        let start = header.to_ascii_lowercase().find("digest")?;
        let values = params(&header[start + 6..]);
        let get = |k: &str| {
            values
                .iter()
                .find(|(key, _)| key == k)
                .map(|(_, v)| v.clone())
        };
        let nonce = get("nonce")?;
        let algorithm = get("algorithm");
        if algorithm
            .as_deref()
            .is_some_and(|a| !a.eq_ignore_ascii_case("MD5"))
        {
            return None;
        }
        let qop = get("qop").and_then(|raw| {
            raw.split(',')
                .any(|q| q.trim().eq_ignore_ascii_case("auth"))
                .then(|| "auth".to_string())
        });
        Some(Challenge {
            realm: get("realm").unwrap_or_default(),
            nonce,
            qop,
            opaque: get("opaque"),
            algorithm,
        })
    }

    pub fn authorize(
        &self,
        user: &str,
        password: &str,
        method: &str,
        path: &str,
        count: u32,
        cnonce: &str,
    ) -> String {
        let ha1 = md5_hex(format!("{user}:{}:{password}", self.realm).as_bytes());
        let ha2 = md5_hex(format!("{method}:{path}").as_bytes());
        let nc = format!("{count:08x}");
        let response = match &self.qop {
            Some(qop) => {
                md5_hex(format!("{ha1}:{}:{nc}:{cnonce}:{qop}:{ha2}", self.nonce).as_bytes())
            }
            None => md5_hex(format!("{ha1}:{}:{ha2}", self.nonce).as_bytes()),
        };
        let mut parts = vec![
            format!("username=\"{user}\""),
            format!("realm=\"{}\"", self.realm),
            format!("nonce=\"{}\"", self.nonce),
            format!("uri=\"{path}\""),
            format!("response=\"{response}\""),
        ];
        if let Some(a) = &self.algorithm {
            parts.push(format!("algorithm={a}"));
        }
        if let Some(o) = &self.opaque {
            parts.push(format!("opaque=\"{o}\""));
        }
        if let Some(qop) = &self.qop {
            parts.push(format!("qop={qop}"));
            parts.push(format!("nc={nc}"));
            parts.push(format!("cnonce=\"{cnonce}\""));
        }
        format!("Digest {}", parts.join(", "))
    }
}

pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut bytes = [0u8; N];
    let read = std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut bytes));
    if read.is_err() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default();
        for (i, b) in bytes.iter_mut().enumerate() {
            *b = (nanos >> (8 * (i % 16))) as u8;
        }
    }
    bytes
}

pub fn cnonce() -> String {
    hex(&random_bytes::<8>())
}

/// `Content-Range` of a 206 that spans the whole body, which some servers send a plain GET.
pub fn covers_whole(content_range: &str, length: usize) -> bool {
    let Some(rest) = content_range.trim().strip_prefix("bytes") else {
        return false;
    };
    let Some((range, total)) = rest.trim().split_once('/') else {
        return false;
    };
    let Some((start, end)) = range.split_once('-') else {
        return false;
    };
    let parse = |s: &str| s.trim().parse::<u64>().ok();
    match (parse(start), parse(end), parse(total)) {
        (Some(0), Some(end), Some(total)) => end + 1 == total && total == length as u64,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn md5_matches_the_reference() {
        assert_eq!(md5_hex(b""), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(
            md5_hex(b"The quick brown fox jumps over the lazy dog"),
            "9e107d9d372bb6826bd81d3542a419d6"
        );
    }

    #[test]
    fn digest_answers_the_rfc_2617_example() {
        let c = Challenge::parse(
            "Digest realm=\"testrealm@host.com\", qop=\"auth,auth-int\", \
             nonce=\"dcd98b7102dd2f0e8b11d0f600bfb0c093\", \
             opaque=\"5ccc069c403ebaf9f0171e9517f40e41\"",
        )
        .unwrap();
        assert_eq!(c.qop.as_deref(), Some("auth"));
        let header = c.authorize(
            "Mufasa",
            "Circle Of Life",
            "GET",
            "/dir/index.html",
            1,
            "0a4f113b",
        );
        assert!(header.contains("response=\"6629fae49393a05397450978507c4ef1\""));
        assert!(header.contains("nc=00000001"));
        assert!(Challenge::parse("Basic realm=\"x\"").is_none());
        assert!(Challenge::parse("Digest nonce=\"n\", algorithm=SHA-256").is_none());
    }

    #[test]
    fn a_partial_answer_counts_only_when_whole() {
        assert!(covers_whole("bytes 0-9/10", 10));
        assert!(!covers_whole("bytes 0-4/10", 5));
        assert!(!covers_whole("", 0));
    }
}
