//! The font for text the user adds: Inter Regular, the same outlines and widths the UI shows.
//!
//! It is embedded whole, never as a subset of the characters in use. A subset would list the
//! letters of a value that a redaction box removed later.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use lopdf::{dictionary, Document, Object, ObjectId, Stream};

use super::compressor::encode_flate;

const TTF: &[u8] = include_bytes!("../../fonts/Inter-Regular.ttf");

pub struct TextFont {
    glyphs: BTreeMap<char, u16>,
    /// Advance per glyph, in em.
    advances: Vec<f32>,
    /// Heights above and below the baseline, in em (both positive).
    pub ascent: f32,
    pub descent: f32,
    bbox: [f32; 4],
}

fn u16_at(b: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([b[at], b[at + 1]])
}

fn i16_at(b: &[u8], at: usize) -> i16 {
    u16_at(b, at) as i16
}

fn u32_at(b: &[u8], at: usize) -> usize {
    u32::from_be_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]) as usize
}

fn table<'a>(ttf: &'a [u8], tag: &[u8; 4]) -> &'a [u8] {
    (0..u16_at(ttf, 4) as usize)
        .map(|i| &ttf[12 + 16 * i..28 + 16 * i])
        .find(|e| &e[..4] == tag)
        .map(|e| &ttf[u32_at(e, 8)..u32_at(e, 8) + u32_at(e, 12)])
        .expect("bundled font table")
}

/// Reads a format 4 (BMP) character map, the only one the bundled font has.
fn char_map(cmap: &[u8]) -> BTreeMap<char, u16> {
    let sub = (0..u16_at(cmap, 2) as usize).map(|i| &cmap[u32_at(cmap, 8 + 8 * i)..]).find(|s| u16_at(s, 0) == 4).expect("format 4 cmap");
    let seg2 = u16_at(sub, 6) as usize;
    let (ends, starts, deltas, offsets) = (14, 16 + seg2, 16 + 2 * seg2, 16 + 3 * seg2);
    let mut out = BTreeMap::new();
    for s in (0..seg2).step_by(2) {
        let (start, end) = (u16_at(sub, starts + s), u16_at(sub, ends + s));
        let (delta, offset) = (u16_at(sub, deltas + s), u16_at(sub, offsets + s) as usize);
        for c in start..=end {
            let glyph = match offset {
                0 => c.wrapping_add(delta),
                _ => match u16_at(sub, offsets + s + offset + 2 * (c - start) as usize) {
                    0 => 0,
                    g => g.wrapping_add(delta),
                },
            };
            if let Some(ch) = char::from_u32(c as u32).filter(|_| glyph != 0 && c != 0xFFFF) {
                out.insert(ch, glyph);
            }
        }
    }
    out
}

pub fn font() -> &'static TextFont {
    static FONT: OnceLock<TextFont> = OnceLock::new();
    FONT.get_or_init(|| {
        let (head, hhea, hmtx) = (table(TTF, b"head"), table(TTF, b"hhea"), table(TTF, b"hmtx"));
        let em = u16_at(head, 18) as f32;
        let metrics = u16_at(hhea, 34) as usize;
        let count = u16_at(table(TTF, b"maxp"), 4) as usize;
        TextFont {
            glyphs: char_map(table(TTF, b"cmap")),
            advances: (0..count).map(|g| u16_at(hmtx, 4 * g.min(metrics - 1)) as f32 / em).collect(),
            ascent: i16_at(hhea, 4) as f32 / em,
            descent: -i16_at(hhea, 6) as f32 / em,
            bbox: [36, 38, 40, 42].map(|at| i16_at(head, at) as f32 / em),
        }
    })
}

impl TextFont {
    /// Glyph id and advance (em) of a character, if the font has it.
    pub fn glyph(&self, c: char) -> Option<(u16, f32)> {
        self.glyphs.get(&c).map(|&g| (g, self.advances[g as usize]))
    }

    /// Width of a line in em. Characters without a glyph count as nothing.
    pub fn width(&self, s: &str) -> f32 {
        s.chars().filter_map(|c| self.glyph(c)).map(|g| g.1).sum()
    }

    /// The characters of `s` that cannot be printed, each once.
    pub fn unsupported(&self, s: &str) -> String {
        let mut out = String::new();
        for c in s.chars().filter(|c| !matches!(c, '\n' | '\r') && !self.glyphs.contains_key(c)) {
            if !out.contains(c) {
                out.push(c);
            }
        }
        out
    }
}

/// Adds the font to a document as a composite font whose two-byte codes are glyph ids.
pub fn embed(doc: &mut Document) -> ObjectId {
    let f = font();
    let mil = |v: f32| Object::Integer((v * 1000.0).round() as i64);
    let mut file = Stream::new(dictionary! { "Filter" => "FlateDecode", "Length1" => TTF.len() as i64 }, encode_flate(TTF));
    file.allows_compression = false;
    let file = doc.add_object(file);
    let descriptor = doc.add_object(dictionary! {
        "Type" => "FontDescriptor", "FontName" => "Inter-Regular", "Flags" => 32, "ItalicAngle" => 0, "StemV" => 80,
        "FontBBox" => f.bbox.iter().map(|&v| mil(v)).collect::<Vec<_>>(),
        "Ascent" => mil(f.ascent), "Descent" => mil(-f.descent), "CapHeight" => 727, "FontFile2" => file,
    });
    let widths: Vec<Object> = f.advances.iter().map(|&w| mil(w)).collect();
    let descendant = doc.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "CIDFontType2", "BaseFont" => "Inter-Regular", "CIDToGIDMap" => "Identity",
        "CIDSystemInfo" => dictionary! { "Registry" => Object::string_literal("Adobe"), "Ordering" => Object::string_literal("Identity"), "Supplement" => 0 },
        "FontDescriptor" => descriptor, "DW" => 0, "W" => vec![0.into(), Object::Array(widths)],
    });
    // One character per glyph: the lowest wins, so a space is not read back as a no-break space.
    let mut chars: BTreeMap<u16, char> = BTreeMap::new();
    for (&c, &g) in &f.glyphs {
        chars.entry(g).or_insert(c);
    }
    let mut map = String::from(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
         /CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
    );
    for chunk in chars.iter().collect::<Vec<_>>().chunks(100) {
        map.push_str(&format!("{} beginbfchar\n", chunk.len()));
        chunk.iter().for_each(|(g, c)| map.push_str(&format!("<{g:04X}> <{:04X}>\n", **c as u32)));
        map.push_str("endbfchar\n");
    }
    map.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    let to_unicode = doc.add_object(super::content::new_content_stream(map.into_bytes()));
    doc.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "Type0", "BaseFont" => "Inter-Regular", "Encoding" => "Identity-H",
        "DescendantFonts" => vec![Object::Reference(descendant)], "ToUnicode" => to_unicode,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn covers_german_and_neighbours() {
        let f = font();
        assert_eq!(f.unsupported("Grüße aus Österreich: ÄÖÜ ß ẞ, 5 € – „ja“ Čapek Łukasz Őr"), "");
        assert_eq!(f.unsupported("a漢b漢\n🙂"), "漢🙂");
        // Values of the bundled font: 2048 units per em, ascender 1984, descender -494.
        assert!((f.ascent - 0.96875).abs() < 1e-6 && (f.descent - 0.2412).abs() < 1e-3);
        assert!(f.width("iii") < f.width("WWW") && f.width("AB") > f.width("A"));
    }
}
