//! Pictures behind an http url (`CommonTargetIcon`'s network image): kept in a disk cache as
//! `DefaultCacheManager` keeps them, decoded (PNG, JPEG, SVG) and shrunk to an icon's size,
//! kept here by url, `None` once a url turned out to hold none. A `data:` url is decoded in place.

use crate::app_icons::{decode_png, Pixels};
use crate::panics::LockExt;
use serde::{Deserialize, Serialize};
use slint::{Rgba8Pixel, SharedPixelBuffer};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Large enough for a 56px plate at 3x density.
pub const MAX_SIDE: u32 = 144;
const MAX_BYTES: u64 = 4 << 20;
/// `Config`'s `stalePeriod` and `maxNrOfCacheObjects`.
const STALE_PERIOD: Duration = Duration::from_secs(30 * 86_400);
const MAX_OBJECTS: usize = 200;
/// `getObjectsOverCapacity` spares what was used within a day.
const RECENT: Duration = Duration::from_secs(86_400);
/// `HttpGetResponse.validTill` without a cache-control header.
const DEFAULT_MAX_AGE: u64 = 7 * 86_400;
const RETRY_AFTER: Duration = Duration::from_secs(60);
const TIDY_EVERY: Duration = Duration::from_secs(600);
const INDEX_FILE: &str = "index.json";

#[derive(Default)]
pub struct Cache {
    images: HashMap<String, Option<Pixels>>,
    failed: HashMap<String, Instant>,
    pending: Vec<String>,
    queued: HashSet<String>,
    stale: HashSet<String>,
}

impl Cache {
    pub fn lookup(&mut self, url: &str) -> Option<Pixels> {
        if is_data_url(url) {
            return self
                .images
                .entry(url.to_string())
                .or_insert_with(|| decode_data_url(url))
                .clone();
        }
        if !crate::icon_sets::is_http_url(url) {
            return None;
        }
        let waiting = self
            .failed
            .get(url)
            .is_some_and(|at| at.elapsed() < RETRY_AFTER);
        match self.images.get(url) {
            Some(Some(image)) => Some(image.clone()),
            Some(None) if waiting => None,
            _ => {
                self.queue(url);
                None
            }
        }
    }

    fn queue(&mut self, url: &str) {
        if self.queued.insert(url.to_string()) {
            self.pending.push(url.to_string());
        }
    }

    fn queue_stale(&mut self, url: &str) {
        self.stale.insert(url.to_string());
        self.queue(url);
    }

    fn take_stale(&mut self, url: &str) -> bool {
        self.stale.remove(url)
    }

    /// The oldest asks first, so a page fills from the top.
    pub fn take_pending(&mut self, limit: usize) -> Vec<String> {
        let n = limit.min(self.pending.len());
        self.pending.drain(..n).collect()
    }

    pub fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    pub fn put(&mut self, url: String, image: Option<Pixels>) {
        self.queued.remove(&url);
        if image.is_some() {
            self.failed.remove(&url);
        } else {
            self.failed.insert(url.clone(), Instant::now());
        }
        self.images.insert(url, image);
    }

    fn refreshed(&mut self, url: String, image: Option<Pixels>) {
        self.queued.remove(&url);
        if let Some(image) = image {
            self.images.insert(url, Some(image));
        }
    }
}

pub fn cache() -> &'static Mutex<Cache> {
    static CACHE: std::sync::OnceLock<Mutex<Cache>> = std::sync::OnceLock::new();
    CACHE.get_or_init(Default::default)
}

pub fn is_data_url(url: &str) -> bool {
    url.starts_with("data:")
}

/// What `CommonTargetIcon` can draw: an http url or a data url.
pub fn is_image_src(src: &str) -> bool {
    is_data_url(src) || crate::icon_sets::is_http_url(src)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Png,
    Jpeg,
    Svg,
}

/// The format the bytes themselves say, whatever the url or the server called them.
pub fn sniff(bytes: &[u8]) -> Option<Format> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some(Format::Png);
    }
    if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        return Some(Format::Jpeg);
    }
    let head = &bytes[..bytes.len().min(1024)];
    let head = head.strip_prefix(b"\xef\xbb\xbf").unwrap_or(head);
    let text = String::from_utf8_lossy(head);
    let text = text.trim_start();
    let prolog = ["<?xml", "<!--", "<!DOCTYPE", "<!doctype"];
    if text.starts_with("<svg")
        || (prolog.iter().any(|p| text.starts_with(p)) && text.contains("<svg"))
    {
        return Some(Format::Svg);
    }
    None
}

fn format_of_mime(mime: &str) -> Option<Format> {
    match mime {
        "image/png" => Some(Format::Png),
        "image/jpeg" | "image/jpg" | "image/pjpeg" => Some(Format::Jpeg),
        "image/svg+xml" => Some(Format::Svg),
        _ => None,
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct DataUrl {
    pub mime: String,
    pub bytes: Vec<u8>,
}

/// `data:[<mime>][;<param>]*[;base64],<payload>`; a payload without `base64` is
/// percent-encoded (or plain) text.
pub fn parse_data_url(url: &str) -> Option<DataUrl> {
    let (meta, payload) = url.strip_prefix("data:")?.split_once(',')?;
    let mut params = meta.split(';');
    let mime = params
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let encoded = params.any(|p| p.trim().eq_ignore_ascii_case("base64"));
    let raw = percent_decode(payload);
    let bytes = if encoded {
        base64(std::str::from_utf8(&raw).ok()?)?
    } else {
        raw
    };
    (!bytes.is_empty()).then_some(DataUrl { mime, bytes })
}

pub fn percent_decode(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        match (bytes[i], bytes.get(i + 1), bytes.get(i + 2)) {
            (b'%', Some(&h), Some(&l)) if hex(h).is_some() && hex(l).is_some() => {
                out.push((hex(h).unwrap() * 16 + hex(l).unwrap()) as u8);
                i += 3;
            }
            (b, _, _) => {
                out.push(b);
                i += 1;
            }
        }
    }
    out
}

pub fn decode_data_url(url: &str) -> Option<Pixels> {
    let data = parse_data_url(url)?;
    let format = sniff(&data.bytes).or_else(|| format_of_mime(&data.mime))?;
    decode_as(&data.bytes, format)
}

/// Downloaded bytes, by what they hold.
pub fn decode(bytes: &[u8]) -> Option<Pixels> {
    decode_as(bytes, sniff(bytes)?)
}

fn decode_as(bytes: &[u8], format: Format) -> Option<Pixels> {
    match format {
        Format::Png => decode_png(bytes).map(|p| shrink(&p, MAX_SIDE)),
        Format::Jpeg => decode_jpeg(bytes).map(|p| shrink(&p, MAX_SIDE)),
        Format::Svg => render_svg(bytes, MAX_SIDE),
    }
}

/// A photo too large to decode within `max_alloc` is refused rather than shrunk.
pub fn decode_jpeg(bytes: &[u8]) -> Option<Pixels> {
    let mut reader =
        image::ImageReader::with_format(std::io::Cursor::new(bytes), image::ImageFormat::Jpeg);
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(64 << 20);
    reader.limits(limits);
    let rgba = reader.decode().ok()?.into_rgba8();
    let (w, h) = rgba.dimensions();
    let raw = rgba.into_raw();
    Some(SharedPixelBuffer::clone_from_slice(&raw, w, h))
}

/// Drawn so its longer side is `side`, however small its own size; images it names by
/// path stay out, only those inside it as data urls are drawn.
pub fn render_svg(bytes: &[u8], side: u32) -> Option<Pixels> {
    use resvg::{tiny_skia, usvg};
    let options = usvg::Options {
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: usvg::ImageHrefResolver::default_data_resolver(),
            resolve_string: Box::new(|_: &str, _: &usvg::Options| -> Option<usvg::ImageKind> {
                None
            }),
        },
        ..usvg::Options::default()
    };
    let tree = usvg::Tree::from_data(bytes, &options).ok()?;
    let (w, h) = (tree.size().width(), tree.size().height());
    if !(w > 0.0 && h > 0.0 && w.is_finite() && h.is_finite()) {
        return None;
    }
    let scale = side as f32 / w.max(h);
    let pw = ((w * scale).round() as u32).clamp(1, side);
    let ph = ((h * scale).round() as u32).clamp(1, side);
    let mut pixmap = tiny_skia::Pixmap::new(pw, ph)?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    let mut out = SharedPixelBuffer::<Rgba8Pixel>::new(pw, ph);
    for (dst, src) in out.make_mut_slice().iter_mut().zip(pixmap.pixels()) {
        let c = src.demultiply();
        *dst = Rgba8Pixel::new(c.red(), c.green(), c.blue(), c.alpha());
    }
    Some(out)
}

/// Standard or url-safe alphabet, padding and whitespace ignored.
pub fn base64(text: &str) -> Option<Vec<u8>> {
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

pub fn file_name(url: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in url.bytes() {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// `getFileStreamV2`: the disk copy at once, and a stale one fetched again behind it.
pub fn fetch(dir: &Path, url: &str) {
    let again = cache().locked().take_stale(url);
    if !again {
        if let Some((image, fresh)) = from_disk(dir, url) {
            let mut cache = cache().locked();
            cache.put(url.to_string(), Some(image));
            if !fresh {
                cache.queue_stale(url);
            }
            return;
        }
    }
    let image = download_into(dir, url);
    let mut cache = cache().locked();
    if again {
        cache.refreshed(url.to_string(), image);
    } else {
        cache.put(url.to_string(), image);
    }
}

/// `CacheObject`: until when a copy holds, and the tag it is asked again by.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
struct Entry {
    valid_till: u64,
    #[serde(default)]
    etag: Option<String>,
}

static INDEX: Mutex<Option<HashMap<String, Entry>>> = Mutex::new(None);

fn with_index<T>(dir: &Path, save: bool, f: impl FnOnce(&mut HashMap<String, Entry>) -> T) -> T {
    let mut guard = INDEX.locked();
    let index = guard.get_or_insert_with(|| {
        std::fs::read(dir.join(INDEX_FILE))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    });
    let out = f(index);
    if save {
        if let Ok(bytes) = serde_json::to_vec(index) {
            let _ = std::fs::create_dir_all(dir);
            let _ = std::fs::write(dir.join(INDEX_FILE), bytes);
        }
    }
    out
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// `touched` is the file's modified time.
fn touch(path: &Path) {
    let _ = std::fs::File::options()
        .write(true)
        .open(path)
        .and_then(|f| f.set_modified(SystemTime::now()));
}

fn from_disk(dir: &Path, url: &str) -> Option<(Pixels, bool)> {
    let name = file_name(url);
    let path = dir.join(&name);
    let image = decode(&std::fs::read(&path).ok()?)?;
    touch(&path);
    let fresh = with_index(dir, false, |index| {
        index.get(&name).is_some_and(|e| e.valid_till > now_secs())
    });
    Some((image, fresh))
}

fn download_into(dir: &Path, url: &str) -> Option<Pixels> {
    let name = file_name(url);
    let path = dir.join(&name);
    let etag = with_index(dir, false, |index| {
        index.get(&name).and_then(|e| e.etag.clone())
    })
    .filter(|_| path.is_file());
    match download(url, etag.as_deref())? {
        Fetched::Fresh {
            bytes,
            max_age,
            etag,
        } => {
            let image = decode(&bytes)?;
            let _ = std::fs::create_dir_all(dir);
            std::fs::write(&path, &bytes).ok()?;
            let valid_till = now_secs() + max_age;
            with_index(dir, true, |index| {
                index.insert(name, Entry { valid_till, etag });
            });
            Some(image)
        }
        Fetched::Unchanged { max_age } => {
            let image = decode(&std::fs::read(&path).ok()?)?;
            touch(&path);
            with_index(dir, true, |index| {
                index.entry(name).or_default().valid_till = now_secs() + max_age;
            });
            Some(image)
        }
    }
}

enum Fetched {
    Fresh {
        bytes: Vec<u8>,
        max_age: u64,
        etag: Option<String>,
    },
    Unchanged {
        max_age: u64,
    },
}

fn max_age(cache_control: Option<&str>) -> u64 {
    let mut age = DEFAULT_MAX_AGE;
    for setting in cache_control.unwrap_or_default().split(',') {
        let setting = setting.trim().to_ascii_lowercase();
        if setting == "no-cache" {
            age = 0;
        }
        if let Some(seconds) = setting.strip_prefix("max-age=") {
            match seconds.parse::<u64>() {
                Ok(s) if s > 0 => age = s,
                _ => {}
            }
        }
    }
    age
}

fn download(url: &str, etag: Option<&str>) -> Option<Fetched> {
    let agent: ureq::Agent = crate::profile::app_agent(url)
        .timeout_global(Some(Duration::from_secs(20)))
        .http_status_as_error(false)
        .build()
        .into();
    let mut request = agent
        .get(url)
        .header("User-Agent", crate::profile::USER_AGENT);
    if let Some(etag) = etag {
        request = request.header("If-None-Match", etag);
    }
    let mut response = request.call().ok()?;
    let header = |name: &str| {
        response
            .headers()
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(String::from)
    };
    let max_age = max_age(header("cache-control").as_deref());
    let etag = header("etag");
    match response.status().as_u16() {
        304 => Some(Fetched::Unchanged { max_age }),
        200..=299 => {
            let bytes = response
                .body_mut()
                .with_config()
                .limit(MAX_BYTES)
                .read_to_vec()
                .ok()?;
            Some(Fetched::Fresh {
                bytes,
                max_age,
                etag,
            })
        }
        _ => None,
    }
}

/// `_cleanupCache`: what went unused for the stale period goes, then the least recently used
/// past the cap, sparing what was used within a day.
pub fn tidy(dir: &Path) {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    {
        let mut last = LAST.locked();
        if last.is_some_and(|at| at.elapsed() < TIDY_EVERY) {
            return;
        }
        *last = Some(Instant::now());
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let now = SystemTime::now();
    let mut files: Vec<(Duration, String)> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let touched = e.metadata().and_then(|m| m.modified()).ok()?;
            (name != INDEX_FILE).then(|| (now.duration_since(touched).unwrap_or_default(), name))
        })
        .collect();
    files.sort();
    let removed: Vec<String> = files
        .into_iter()
        .enumerate()
        .filter(|(i, (idle, _))| *idle > STALE_PERIOD || (*i >= MAX_OBJECTS && *idle > RECENT))
        .filter(|(_, (_, name))| std::fs::remove_file(dir.join(name)).is_ok())
        .map(|(_, (_, name))| name)
        .collect();
    if !removed.is_empty() {
        with_index(dir, true, |index| {
            for name in &removed {
                index.remove(name);
            }
        });
    }
}

/// Box-averages a picture down so its longer side is at most `side`.
pub fn shrink(p: &Pixels, side: u32) -> Pixels {
    let (w, h) = (p.width(), p.height());
    let longer = w.max(h);
    if longer <= side || w == 0 || h == 0 {
        return p.clone();
    }
    let (nw, nh) = (
        (w * side / longer).max(1) as usize,
        (h * side / longer).max(1) as usize,
    );
    let (w, h) = (w as usize, h as usize);
    let src = p.as_slice();
    let mut out = SharedPixelBuffer::<Rgba8Pixel>::new(nw as u32, nh as u32);
    let dst = out.make_mut_slice();
    for y in 0..nh {
        let (y0, y1) = (y * h / nh, ((y + 1) * h / nh).max(y * h / nh + 1));
        for x in 0..nw {
            let (x0, x1) = (x * w / nw, ((x + 1) * w / nw).max(x * w / nw + 1));
            let mut sum = [0u32; 4];
            for sy in y0..y1 {
                for px in &src[sy * w + x0..sy * w + x1] {
                    let a = px.a as u32;
                    sum[0] += px.r as u32 * a;
                    sum[1] += px.g as u32 * a;
                    sum[2] += px.b as u32 * a;
                    sum[3] += a;
                }
            }
            let n = ((y1 - y0) * (x1 - x0)) as u32;
            dst[y * nw + x] = if sum[3] == 0 {
                Rgba8Pixel::new(0, 0, 0, 0)
            } else {
                Rgba8Pixel::new(
                    (sum[0] / sum[3]) as u8,
                    (sum[1] / sum[3]) as u8,
                    (sum[2] / sum[3]) as u8,
                    (sum[3] / n) as u8,
                )
            };
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_wait_once_in_order() {
        let mut c = Cache::default();
        assert!(c.lookup("https://h.example/a.png").is_none());
        assert!(c.lookup("https://h.example/b.png").is_none());
        assert!(c.lookup("https://h.example/a.png").is_none());
        assert!(c.lookup("not a url").is_none());
        assert_eq!(
            c.take_pending(1),
            vec!["https://h.example/a.png".to_string()]
        );
        c.put("https://h.example/a.png".into(), None);
        assert!(c.lookup("https://h.example/a.png").is_none());
        assert_eq!(c.take_pending(9).len(), 1);
        assert!(!c.has_pending());
    }

    #[test]
    fn a_failed_url_is_asked_again_after_a_while() {
        let url = "https://h.example/a.png";
        let mut c = Cache::default();
        c.lookup(url);
        c.take_pending(9);
        c.put(url.into(), None);
        assert!(c.lookup(url).is_none());
        assert!(!c.has_pending());
        if let Some(past) = Instant::now().checked_sub(RETRY_AFTER * 2) {
            c.failed.insert(url.into(), past);
            assert!(c.lookup(url).is_none());
            assert_eq!(c.take_pending(9), vec![url.to_string()]);
        }
    }

    #[test]
    fn copies_hold_as_cache_control_says() {
        assert_eq!(max_age(None), DEFAULT_MAX_AGE);
        assert_eq!(max_age(Some("public, Max-Age=300")), 300);
        assert_eq!(max_age(Some("max-age=0")), DEFAULT_MAX_AGE);
        assert_eq!(max_age(Some("no-cache")), 0);
    }

    #[test]
    fn the_disk_cache_keeps_the_recently_used_two_hundred() {
        let dir = std::env::temp_dir().join(format!("sc-icons-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let day = Duration::from_secs(86_400);
        for i in 0..203 {
            let path = dir.join(format!("{i:03}"));
            std::fs::write(&path, b"x").unwrap();
            let idle = if i == 0 {
                day * 31
            } else {
                day * 2 + Duration::from_secs(i)
            };
            let f = std::fs::File::options().write(true).open(&path).unwrap();
            f.set_modified(SystemTime::now() - idle).unwrap();
        }
        tidy(&dir);
        let left: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| n != INDEX_FILE)
            .collect();
        assert_eq!(left.len(), MAX_OBJECTS);
        for gone in ["000", "201", "202"] {
            assert!(!left.contains(&gone.to_string()));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn data_urls_decode_without_waiting() {
        assert_eq!(base64("aGk=").unwrap(), b"hi");
        assert_eq!(base64("aGVs bG8").unwrap(), b"hello");
        assert_eq!(base64("_-8").unwrap(), [0xff, 0xef]);
        assert!(base64("a*b").is_none());
        let mut png = Vec::new();
        {
            let mut e = ::png::Encoder::new(&mut png, 2, 1);
            e.set_color(::png::ColorType::Rgba);
            e.set_depth(::png::BitDepth::Eight);
            let mut w = e.write_header().unwrap();
            w.write_image_data(&[1, 2, 3, 255, 4, 5, 6, 255]).unwrap();
        }
        let url = format!("data:image/png;base64,{}", encode(&png));
        let mut c = Cache::default();
        let p = c.lookup(&url).unwrap();
        assert_eq!((p.width(), p.height()), (2, 1));
        assert!(!c.has_pending());
        assert!(c.lookup("data:image/svg+xml;base64,PGh0bWw+").is_none());
        assert!(is_image_src(&url) && is_image_src("https://h.example/a.png"));
        assert!(!is_image_src("a.png"));
    }

    fn encode(bytes: &[u8]) -> String {
        const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in bytes.chunks(3) {
            let n = chunk.iter().fold(0u32, |a, b| (a << 8) | *b as u32) << (8 * (3 - chunk.len()));
            for i in 0..=chunk.len() {
                out.push(A[(n >> (18 - 6 * i) & 63) as usize] as char);
            }
        }
        out
    }

    const SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="5"><rect width="10" height="5" fill="#ff0000"/></svg>"##;

    #[test]
    fn formats_are_told_by_their_bytes() {
        assert_eq!(sniff(b"\x89PNG\r\n\x1a\nrest"), Some(Format::Png));
        assert_eq!(sniff(SVG.as_bytes()), Some(Format::Svg));
        assert_eq!(
            sniff(b"\xef\xbb\xbf\n  <?xml version=\"1.0\"?>\n<!-- x -->\n<svg/>"),
            Some(Format::Svg)
        );
        assert_eq!(sniff(b"<!DOCTYPE svg><svg/>"), Some(Format::Svg));
        assert_eq!(sniff(b"<?xml version=\"1.0\"?><html/>"), None);
        assert_eq!(sniff(b"<html><svg/></html>"), None);
        assert_eq!(sniff(b""), None);
    }

    fn jpeg(w: u32, h: u32, rgb: [u8; 3]) -> Vec<u8> {
        let data: Vec<u8> = (0..w * h).flat_map(|_| rgb).collect();
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 95)
            .encode(&data, w, h, image::ExtendedColorType::Rgb8)
            .unwrap();
        out
    }

    #[test]
    fn jpeg_decodes_from_bytes_and_data_urls() {
        let bytes = jpeg(16, 8, [0, 0, 255]);
        assert_eq!(sniff(&bytes), Some(Format::Jpeg));
        let p = decode(&bytes).unwrap();
        assert_eq!((p.width(), p.height()), (16, 8));
        let px = p.as_slice()[0];
        assert!(
            px.b > 230 && px.r < 25 && px.g < 25 && px.a == 255,
            "{px:?}"
        );
        let big = decode(&jpeg(300, 150, [9, 9, 9])).unwrap();
        assert_eq!((big.width(), big.height()), (MAX_SIDE, MAX_SIDE / 2));
        for mime in ["image/jpeg", "image/jpg", "application/octet-stream"] {
            let url = format!("data:{mime};base64,{}", encode(&bytes));
            let p = decode_data_url(&url).unwrap_or_else(|| panic!("{mime}"));
            assert_eq!(p.width(), 16);
        }
        assert!(decode(&[0xff, 0xd8, 0xff, 0xe0, 0, 0]).is_none());
    }

    #[test]
    fn data_urls_read_base64_percent_and_plain_payloads() {
        let plain = parse_data_url("data:image/svg+xml;utf8,<svg a='#1'/>").unwrap();
        assert_eq!(plain.mime, "image/svg+xml");
        assert_eq!(plain.bytes, b"<svg a='#1'/>");
        let pct = parse_data_url("data:image/svg+xml,%3Csvg%20a%3D%271%27%2F%3E").unwrap();
        assert_eq!(pct.bytes, b"<svg a='1'/>");
        let b64 = parse_data_url("data:Image/SVG+XML;charset=utf-8;BASE64,PHN2Zy8+").unwrap();
        assert_eq!(b64.mime, "image/svg+xml");
        assert_eq!(b64.bytes, b"<svg/>");
        assert_eq!(percent_decode("a%2"), b"a%2");
        assert_eq!(percent_decode("%zz%41"), b"%zzA");
        assert!(parse_data_url("data:image/png;base64,").is_none());
        assert!(parse_data_url("data:image/png;base64,a*b").is_none());
        assert!(parse_data_url("image/png;base64,aGk=").is_none());
        assert!(parse_data_url("data:text/plain").is_none());
    }

    #[test]
    fn svg_draws_at_the_icon_size() {
        let p = render_svg(SVG.as_bytes(), MAX_SIDE).unwrap();
        assert_eq!((p.width(), p.height()), (MAX_SIDE, MAX_SIDE / 2));
        assert_eq!(p.as_slice()[0], Rgba8Pixel::new(255, 0, 0, 255));
        let p = decode(SVG.as_bytes()).unwrap();
        assert_eq!(p.width(), MAX_SIDE);
        assert!(render_svg(b"<svg", MAX_SIDE).is_none());
        let external = r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="4" height="4"><image width="4" height="4" xlink:href="/etc/hostname"/></svg>"#;
        let p = render_svg(external.as_bytes(), 8).unwrap();
        assert!(p.as_slice().iter().all(|px| px.a == 0));
    }

    #[test]
    fn svg_data_urls_decode_in_any_encoding() {
        let encoded: String = SVG
            .bytes()
            .map(|b| match b {
                b'<' | b'>' | b'"' | b'#' | b' ' => format!("%{b:02X}"),
                _ => (b as char).to_string(),
            })
            .collect();
        let urls = [
            format!("data:image/svg+xml;base64,{}", encode(SVG.as_bytes())),
            format!("data:image/svg+xml;charset=utf-8,{encoded}"),
            format!("data:image/svg+xml;utf8,{SVG}"),
            format!(
                "data:application/octet-stream;base64,{}",
                encode(SVG.as_bytes())
            ),
        ];
        let mut c = Cache::default();
        for url in &urls {
            let p = c.lookup(url).unwrap_or_else(|| panic!("{url}"));
            assert_eq!((p.width(), p.height()), (MAX_SIDE, MAX_SIDE / 2), "{url}");
        }
    }

    #[test]
    fn shrinks_by_the_longer_side_keeping_colour() {
        let mut p = SharedPixelBuffer::<Rgba8Pixel>::new(400, 200);
        for px in p.make_mut_slice() {
            *px = Rgba8Pixel::new(10, 20, 30, 255);
        }
        let s = shrink(&p, 100);
        assert_eq!((s.width(), s.height()), (100, 50));
        assert_eq!(s.as_slice()[0], Rgba8Pixel::new(10, 20, 30, 255));
        let small = SharedPixelBuffer::<Rgba8Pixel>::new(20, 20);
        assert_eq!(shrink(&small, 100).width(), 20);
    }

    #[test]
    fn transparent_pixels_do_not_darken_edges() {
        let mut p = SharedPixelBuffer::<Rgba8Pixel>::new(2, 1);
        p.make_mut_slice()[0] = Rgba8Pixel::new(200, 0, 0, 255);
        let s = shrink(&p, 1);
        assert_eq!(s.as_slice()[0], Rgba8Pixel::new(200, 0, 0, 127));
    }
}
