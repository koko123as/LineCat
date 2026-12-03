//! The font families the font page lists (plugins/rust_api's `fonts`) and the text scale
//! the theme page sets (`_TextScaleFactorItem`).

use std::collections::HashSet;

pub const MIN_SCALE: f32 = 0.8;
pub const MAX_SCALE: f32 = 1.4;
pub const STEP: f32 = 0.05;

/// Android's named families from its fonts.xml, each under the family name its font file
/// carries, since Slint finds fonts by that name and not by the fonts.xml one.
pub fn system_families() -> Vec<String> {
    sort_families(aliases().iter().map(|(_, real)| real.clone()))
}

/// The family Slint knows a name by: a fonts.xml name becomes its font's own.
pub fn resolve(name: &str) -> String {
    aliases()
        .iter()
        .find(|(alias, _)| alias == name)
        .map(|(_, real)| real.clone())
        .unwrap_or_else(|| name.to_owned())
}

/// The fixed-width face, as `resolve` gives fonts.xml's `monospace`.
pub fn mono() -> String {
    resolve("monospace")
}

fn aliases() -> &'static [(String, String)] {
    static ALIASES: std::sync::OnceLock<Vec<(String, String)>> = std::sync::OnceLock::new();
    ALIASES.get_or_init(|| {
        #[cfg(target_os = "android")]
        let aliases = std::fs::read_to_string("/system/etc/fonts.xml")
            .map(|xml| {
                named_fonts(&xml)
                    .into_iter()
                    .filter_map(|f| {
                        let path = std::path::Path::new("/system/fonts").join(&f.file);
                        read_family(&path, f.index).map(|real| (f.name, real))
                    })
                    .collect()
            })
            .unwrap_or_default();
        #[cfg(not(target_os = "android"))]
        let aliases = Vec::new();
        aliases
    })
}

/// Case-insensitive and in UTF-16 order; hidden families start with a dot.
pub fn sort_families(families: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut unique: Vec<(String, String)> = families
        .into_iter()
        .filter_map(|family| {
            let name = family.trim();
            if name.is_empty() || name.starts_with('.') {
                return None;
            }
            let key = name.to_lowercase();
            seen.insert(key.clone()).then(|| (key, name.to_owned()))
        })
        .collect();
    unique.sort_by(|(a, _), (b, _)| a.encode_utf16().cmp(b.encode_utf16()));
    unique.into_iter().map(|(_, name)| name).collect()
}

fn is_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

#[derive(Debug, PartialEq)]
pub struct NamedFont {
    pub name: String,
    pub file: String,
    pub index: u32,
}

/// Every named `<family>` with its first font; an unnamed family is a language's fallback.
pub fn named_fonts(xml: &str) -> Vec<NamedFont> {
    let mut fonts = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find("<family") {
        rest = &rest[start + "<family".len()..];
        if rest.bytes().next().is_none_or(is_word) {
            continue;
        }
        let tag = &rest[..rest.find('>').unwrap_or(rest.len())];
        let Some(name) = attribute(tag, "name") else {
            continue;
        };
        let body = &rest[..rest.find("</family>").unwrap_or(rest.len())];
        if let Some(font) = first_font(body) {
            fonts.push(NamedFont {
                name: name.to_owned(),
                ..font
            });
        }
    }
    fonts
}

fn first_font(body: &str) -> Option<NamedFont> {
    let mut rest = body;
    loop {
        let start = rest.find("<font")?;
        rest = &rest[start + "<font".len()..];
        if !rest.bytes().next().is_none_or(is_word) {
            break;
        }
    }
    let close = rest.find('>')?;
    let tag = &rest[..close];
    let text = &rest[close + 1..];
    let file = text[..text.find('<').unwrap_or(text.len())].trim();
    (!file.is_empty()).then(|| NamedFont {
        name: String::new(),
        file: file.to_owned(),
        index: attribute(tag, "index")
            .and_then(|i| i.parse().ok())
            .unwrap_or(0),
    })
}

/// The family a font file names itself by, read from its `name` table alone.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn read_family(path: &std::path::Path, index: u32) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path).ok()?;
    let mut read = |offset: u64, len: usize| -> Option<Vec<u8>> {
        let mut buf = vec![0; len];
        file.seek(SeekFrom::Start(offset)).ok()?;
        file.read_exact(&mut buf).ok()?;
        Some(buf)
    };
    let head = read(0, 12)?;
    let dir = if &head[..4] == b"ttcf" {
        let at = read(12 + 4 * u64::from(index), 4)?;
        u64::from(be32(&at, 0)?)
    } else {
        0
    };
    let count = be16(&read(dir + 4, 2)?, 0)?;
    let records = read(dir + 12, 16 * usize::from(count))?;
    let record = records.chunks_exact(16).find(|r| &r[..4] == b"name")?;
    let table = read(u64::from(be32(record, 8)?), be32(record, 12)? as usize)?;
    family_of(&table)
}

fn be16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn be32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// The typographic family, else the family, preferring English, as fontique keys fonts.
pub fn family_of(table: &[u8]) -> Option<String> {
    let count = usize::from(be16(table, 2)?);
    let strings = usize::from(be16(table, 4)?);
    let mut records = Vec::with_capacity(count);
    for i in 0..count {
        let field = |o: usize| be16(table, 6 + 12 * i + o);
        records.push([
            field(0)?,
            field(2)?,
            field(4)?,
            field(6)?,
            field(8)?,
            field(10)?,
        ]);
    }
    let decode = |r: &[u16; 6]| -> Option<String> {
        let start = strings + usize::from(r[5]);
        let bytes = table.get(start..start + usize::from(r[4]))?;
        let text = match r[0] {
            0 | 3 => {
                let units: Vec<u16> = bytes
                    .chunks_exact(2)
                    .map(|c| u16::from_be_bytes([c[0], c[1]]))
                    .collect();
                String::from_utf16(&units).ok()?
            }
            1 => bytes.iter().map(|&b| char::from(b)).collect(),
            _ => return None,
        };
        let text = text.trim().to_owned();
        (!text.is_empty()).then_some(text)
    };
    let english = |r: &[u16; 6]| match r[0] {
        3 => r[2] & 0xff == 0x09,
        1 => r[2] == 0,
        _ => true,
    };
    [16, 1].into_iter().find_map(|id| {
        let named: Vec<&[u16; 6]> = records.iter().filter(|r| r[3] == id).collect();
        let first = named.iter().copied().filter(|r| english(r));
        first.chain(named.iter().copied()).find_map(decode)
    })
}

fn attribute<'a>(tag: &'a str, key: &str) -> Option<&'a str> {
    let bytes = tag.as_bytes();
    let pattern = format!("{key}=\"");
    let mut from = 0;
    while let Some(at) = tag[from..].find(&pattern) {
        let at = from + at;
        let value = at + pattern.len();
        if at == 0 || !is_word(bytes[at - 1]) {
            let end = tag[value..].find('"')?;
            return (end > 0).then(|| &tag[value..value + end]);
        }
        from = value;
    }
    None
}

/// The scale text is drawn at: the chosen one, or the system's within the slider's range.
pub fn effective_scale(enable: bool, scale: f32, system: f32) -> f32 {
    if enable {
        scale.clamp(MIN_SCALE, MAX_SCALE)
    } else {
        system.clamp(MIN_SCALE, MAX_SCALE)
    }
}

/// A slider value on its 5% divisions.
pub fn snap(value: f32) -> f32 {
    let steps = ((value.clamp(MIN_SCALE, MAX_SCALE) - MIN_SCALE) / STEP).round();
    ((MIN_SCALE + steps * STEP) * 100.0).round() / 100.0
}

/// The families whose names hold `query`, ignoring case.
pub fn matching(families: &[String], query: &str) -> Vec<String> {
    let query = query.trim().to_lowercase();
    families
        .iter()
        .filter(|f| query.is_empty() || f.to_lowercase().contains(&query))
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_the_named_families_of_a_fonts_xml() {
        let xml = r#"
<familyset version="23">
  <family name="sans-serif" varied="true">
    <font weight="400" style="normal">Roboto-Regular.ttf
      <axis tag="wght" stylevalue="400" />
    </font>
  </family>
  <alias name="arial" to="sans-serif" />
  <family lang="zh-Hans">
    <font weight="400" style="normal" index="2">NotoSansCJK-Regular.ttc</font>
  </family>
  <family
      name="serif-monospace">
    <font weight="400" style="normal">CutiveMono.ttf</font>
  </family>
  <family fallbackFor="serif" xname="no">
  </family>
</familyset>
"#;
        let fonts = named_fonts(xml);
        let font = |name: &str, file: &str| NamedFont {
            name: name.into(),
            file: file.into(),
            index: 0,
        };
        assert_eq!(
            fonts,
            [
                font("sans-serif", "Roboto-Regular.ttf"),
                font("serif-monospace", "CutiveMono.ttf"),
            ]
        );
    }

    fn name_table(records: &[(u16, u16, u16, &str)]) -> Vec<u8> {
        let mut head = vec![0, 0];
        head.extend((records.len() as u16).to_be_bytes());
        head.extend(((6 + 12 * records.len()) as u16).to_be_bytes());
        let mut strings = Vec::new();
        for &(platform, language, id, text) in records {
            let bytes: Vec<u8> = if platform == 1 {
                text.bytes().collect()
            } else {
                text.encode_utf16().flat_map(u16::to_be_bytes).collect()
            };
            for v in [
                platform,
                1,
                language,
                id,
                bytes.len() as u16,
                strings.len() as u16,
            ] {
                head.extend(v.to_be_bytes());
            }
            strings.extend(bytes);
        }
        head.extend(strings);
        head
    }

    #[test]
    fn a_font_names_its_typographic_family_in_english_first() {
        let table = name_table(&[
            (3, 0x804, 16, "思源黑体"),
            (3, 0x409, 1, "Noto Sans CJK SC Regular"),
            (3, 0x409, 16, "Noto Sans CJK SC"),
        ]);
        assert_eq!(family_of(&table).as_deref(), Some("Noto Sans CJK SC"));
        let table = name_table(&[(1, 0, 1, "Droid Sans Mono"), (3, 0x411, 1, "ドロイド")]);
        assert_eq!(family_of(&table).as_deref(), Some("Droid Sans Mono"));
        assert_eq!(family_of(&[]), None);
    }

    #[test]
    fn sorts_without_case_and_drops_duplicates_and_hidden_ones() {
        let families = [
            "Segoe UI",
            " arial ",
            ".AppleSystemUIFont",
            "",
            "segoe ui",
            "Arial",
            "Microsoft YaHei",
        ]
        .map(String::from);
        assert_eq!(
            sort_families(families),
            ["arial", "Microsoft YaHei", "Segoe UI"]
        );
    }

    #[test]
    fn custom_scale_wins_and_the_system_one_is_clamped() {
        assert_eq!(effective_scale(true, 1.25, 2.0), 1.25);
        assert_eq!(effective_scale(false, 1.25, 2.0), MAX_SCALE);
        assert_eq!(effective_scale(false, 1.25, 0.5), MIN_SCALE);
        assert_eq!(effective_scale(false, 1.25, 1.1), 1.1);
    }

    #[test]
    fn slider_values_snap_to_five_percent() {
        assert_eq!(snap(1.012), 1.0);
        assert_eq!(snap(1.074), 1.05);
        assert_eq!(snap(1.39), 1.4);
        assert_eq!(snap(3.0), 1.4);
    }

    #[test]
    fn search_ignores_case() {
        let families = ["sans-serif", "Serif", "monospace"].map(String::from);
        assert_eq!(matching(&families, " SER"), ["sans-serif", "Serif"]);
        assert_eq!(matching(&families, "").len(), 3);
    }
}
