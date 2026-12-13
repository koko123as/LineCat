//! Installed apps' icons (`getPackageIcon`): the shell writes each as a PNG, kept here
//! decoded by package name, `None` once a package turned out to have none.

use crate::panics::LockExt;
use slint::{Rgba8Pixel, SharedPixelBuffer};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Mutex;

pub type Pixels = SharedPixelBuffer<Rgba8Pixel>;

/// `_maxCachedIconBytes`, of decoded pixels; the least recently drawn go first.
pub const MAX_BYTES: usize = 16 << 20;
/// The largest size an icon is drawn at, in logical pixels (`ResizeImage` at 48 lp in FlClash).
pub const DRAWN_SIDE: f32 = 44.0;
const MAX_IMAGES: usize = 256;

#[derive(Default)]
pub struct Cache {
    icons: HashMap<String, Option<Pixels>>,
    pending: HashSet<String>,
    order: VecDeque<String>,
    bytes: usize,
    generation: u64,
}

fn size(icon: &Option<Pixels>) -> usize {
    icon.as_ref().map_or(0, |p| p.as_bytes().len())
}

impl Cache {
    /// The icon when known; an unknown package name waits for the next fetch.
    pub fn lookup(&mut self, name: &str) -> Option<Pixels> {
        if !is_package(name) {
            return None;
        }
        match self.icons.get(name) {
            Some(icon) => {
                let icon = icon.clone();
                self.touch(name);
                icon
            }
            None => {
                self.pending.insert(name.to_string());
                None
            }
        }
    }

    pub fn take_pending(&mut self, limit: usize) -> Vec<String> {
        let names: Vec<String> = self.pending.iter().take(limit).cloned().collect();
        for n in &names {
            self.pending.remove(n);
        }
        names
    }

    pub fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    fn touch(&mut self, name: &str) {
        if let Some(i) = self.order.iter().position(|n| n == name) {
            if let Some(n) = self.order.remove(i) {
                self.order.push_back(n);
            }
        }
    }

    /// Everything, allocations included, so the pixels go back to the system.
    pub fn clear(&mut self) {
        *self = Cache {
            generation: self.generation + 1,
            ..Cache::default()
        };
    }

    pub fn put(&mut self, name: String, icon: Option<Pixels>) {
        if let Some(old) = self.icons.remove(&name) {
            self.bytes -= size(&old);
            self.order.retain(|n| *n != name);
        }
        let added = size(&icon);
        if added > MAX_BYTES {
            return;
        }
        self.bytes += added;
        self.icons.insert(name.clone(), icon);
        self.order.push_back(name);
        while self.bytes > MAX_BYTES {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some(gone) = self.icons.remove(&oldest) {
                self.bytes -= size(&gone);
            }
        }
    }
}

pub fn cache() -> &'static Mutex<Cache> {
    static CACHE: std::sync::OnceLock<Mutex<Cache>> = std::sync::OnceLock::new();
    CACHE.get_or_init(Default::default)
}

#[derive(Default)]
struct Images {
    generation: u64,
    by_name: HashMap<String, ((usize, u32), slint::Image)>,
}

thread_local! {
    static IMAGES: RefCell<Images> = RefCell::new(Images::default());
}

/// The icon as Slint draws it: one image per package at `side` pixels, so the rows that show
/// one app share a buffer instead of each wrapping the pixels anew.
pub fn image(name: &str, side: u32) -> slint::Image {
    let (pixels, generation) = {
        let mut cache = cache().locked();
        (cache.lookup(name), cache.generation)
    };
    let Some(pixels) = pixels else {
        return slint::Image::default();
    };
    IMAGES.with(|images| {
        let mut images = images.borrow_mut();
        if images.generation != generation || images.by_name.len() >= MAX_IMAGES {
            images.by_name.clear();
            images.generation = generation;
        }
        let key = (pixels.as_bytes().as_ptr() as usize, side);
        if let Some((k, image)) = images.by_name.get(name) {
            if *k == key {
                return image.clone();
            }
        }
        let image = slint::Image::from_rgba8(scaled(&pixels, side));
        images
            .by_name
            .insert(name.to_string(), (key, image.clone()));
        image
    })
}

/// `ResizeImage`: a picture larger than `side` square is box-filtered down to it, colours
/// weighted by their alpha so transparent edges do not darken.
pub fn scaled(pixels: &Pixels, side: u32) -> Pixels {
    let (w, h) = (pixels.width(), pixels.height());
    if side == 0 || (w <= side && h <= side) {
        return pixels.clone();
    }
    let ratio = side as f32 / w.max(h) as f32;
    let nw = ((w as f32 * ratio).round() as u32).max(1);
    let nh = ((h as f32 * ratio).round() as u32).max(1);
    let src = pixels.as_slice();
    let mut out = Pixels::new(nw, nh);
    let dst = out.make_mut_slice();
    for y in 0..nh {
        let (y0, y1) = (y * h / nh, ((y + 1) * h / nh).max(y * h / nh + 1));
        for x in 0..nw {
            let (x0, x1) = (x * w / nw, ((x + 1) * w / nw).max(x * w / nw + 1));
            let mut sum = [0u64; 4];
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let p = src[(sy * w + sx) as usize];
                    let a = p.a as u64;
                    sum[0] += p.r as u64 * a;
                    sum[1] += p.g as u64 * a;
                    sum[2] += p.b as u64 * a;
                    sum[3] += a;
                }
            }
            let n = ((y1 - y0) * (x1 - x0)) as u64;
            let colour = |c: u64| if sum[3] == 0 { 0 } else { (c / sum[3]) as u8 };
            dst[(y * nw + x) as usize] = Rgba8Pixel::new(
                colour(sum[0]),
                colour(sum[1]),
                colour(sum[2]),
                (sum[3] / n) as u8,
            );
        }
    }
    out
}

/// A process the Core names by its package: dotted, no path.
pub fn is_package(name: &str) -> bool {
    name.contains('.') && !name.contains('/') && !name.starts_with('.')
}

/// `decode_png` for a picture of at most `max_pixels`, which its header tells before any
/// pixel is decoded.
pub fn decode_png_within(bytes: &[u8], max_pixels: u64) -> Option<Pixels> {
    let reader = png::Decoder::new(bytes).read_info().ok()?;
    let info = reader.info();
    if info.width as u64 * info.height as u64 > max_pixels {
        return None;
    }
    decode_png(bytes)
}

pub fn decode_png(bytes: &[u8]) -> Option<Pixels> {
    let mut decoder = png::Decoder::new(bytes);
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).ok()?;
    let data = &buf[..info.buffer_size()];
    let rgba: Vec<u8> = match info.color_type {
        png::ColorType::Rgba => data.to_vec(),
        png::ColorType::Rgb => data
            .chunks_exact(3)
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => data
            .chunks_exact(2)
            .flat_map(|p| [p[0], p[0], p[0], p[1]])
            .collect(),
        png::ColorType::Grayscale => data.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::Indexed => return None,
    };
    Some(SharedPixelBuffer::clone_from_slice(
        &rgba,
        info.width,
        info.height,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cache_drops_the_least_recently_drawn_past_its_cap() {
        let mut c = Cache::default();
        let mib = || Some(Pixels::new(512, 512));
        for i in 0..16 {
            c.put(format!("a.p{i}"), mib());
        }
        assert!(c.lookup("a.p0").is_some());
        c.put("a.p16".into(), mib());
        assert!(c.lookup("a.p0").is_some());
        assert!(c.lookup("a.p1").is_none());
        assert_eq!(c.bytes, MAX_BYTES);
        c.clear();
        assert_eq!(c.bytes, 0);
        assert!(c.icons.is_empty() && c.order.is_empty());
    }

    fn encode(color: png::ColorType, data: &[u8], w: u32, h: u32) -> Vec<u8> {
        let mut out = Vec::new();
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(color);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header().unwrap().write_image_data(data).unwrap();
        out
    }

    #[test]
    fn decodes_rgba_and_rgb() {
        let rgba = encode(png::ColorType::Rgba, &[1, 2, 3, 4, 5, 6, 7, 8], 2, 1);
        let p = decode_png(&rgba).unwrap();
        assert_eq!((p.width(), p.height()), (2, 1));
        assert_eq!(p.as_slice()[1], Rgba8Pixel::new(5, 6, 7, 8));
        let rgb = encode(png::ColorType::Rgb, &[9, 8, 7], 1, 1);
        assert_eq!(
            decode_png(&rgb).unwrap().as_slice()[0],
            Rgba8Pixel::new(9, 8, 7, 255)
        );
        assert!(decode_png(b"not a png").is_none());
        assert!(decode_png_within(&rgba, 2).is_some());
        assert!(decode_png_within(&rgba, 1).is_none());
    }

    #[test]
    fn a_large_icon_is_scaled_to_its_drawn_size() {
        let mut big = Pixels::new(4, 4);
        for (i, p) in big.make_mut_slice().iter_mut().enumerate() {
            *p = if i % 2 == 0 {
                Rgba8Pixel::new(200, 0, 0, 255)
            } else {
                Rgba8Pixel::new(0, 0, 0, 0)
            };
        }
        let small = scaled(&big, 2);
        assert_eq!((small.width(), small.height()), (2, 2));
        assert_eq!(small.as_slice()[0], Rgba8Pixel::new(200, 0, 0, 127));
        let kept = scaled(&big, 8);
        assert_eq!(kept.as_bytes().as_ptr(), big.as_bytes().as_ptr());
    }

    #[test]
    fn unknown_packages_wait_for_a_fetch() {
        let mut c = Cache::default();
        assert!(c.lookup("com.example.app").is_none());
        assert!(c.lookup("/system/bin/sh").is_none());
        assert!(c.has_pending());
        assert_eq!(c.take_pending(10), vec!["com.example.app".to_string()]);
        c.put("com.example.app".into(), None);
        assert!(c.lookup("com.example.app").is_none());
        assert!(!c.has_pending());
    }
}
