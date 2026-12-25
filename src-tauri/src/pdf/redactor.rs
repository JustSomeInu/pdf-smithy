//! True destructive redaction.
//!
//! For every redaction rectangle (PDF user space) the page content is rewritten:
//! * glyphs whose boxes intersect are removed from `Tj` / `TJ` / `'` / `"` strings and
//!   replaced by equivalent `TJ` spacing, so neighbouring text keeps its position;
//! * image XObjects that intersect are copied and the covered pixels burned to black
//!   (or the image is dropped when it cannot be decoded); inline images are dropped;
//! * form XObjects are rewritten recursively into private copies;
//! * vector paths lying mostly inside a box are dropped;
//! * annotations (links, widgets) overlapping a box are removed;
//! * replacement text (`/ActualText`, `/Alt`) and the embedded page thumbnail are dropped.
//!
//! Finally an opaque black rectangle is painted over each region.
//!
//! The previous content streams become unreferenced and are pruned before saving, so the
//! redacted text cannot be recovered from the output file.

use std::collections::{HashMap, HashSet};

use lopdf::content::{Content, Operation};
use lopdf::{Dictionary, Document, Object, ObjectId, StringFormat};
use serde::Serialize;

use super::compressor::{decode_image, image_stream};
use super::content::{self, dict_get, get_name, get_num, resolve, resolve_dict};
use super::geom::{Matrix, Rect};
use super::std_widths;

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RedactStats {
    pub glyphs_removed: usize,
    pub images_burned: usize,
    pub images_removed: usize,
    pub paths_removed: usize,
    pub annotations_removed: usize,
    /// Boxes covered with a pixelated or blurred image instead of plain black.
    pub obscured: usize,
}

impl RedactStats {
    pub fn add(&mut self, o: &RedactStats) {
        self.glyphs_removed += o.glyphs_removed;
        self.images_burned += o.images_burned;
        self.images_removed += o.images_removed;
        self.paths_removed += o.paths_removed;
        self.annotations_removed += o.annotations_removed;
        self.obscured += o.obscured;
    }
}

/// Marked-content keys that carry a plain-text copy of what is drawn.
const REPLACEMENT_TEXT: [&[u8]; 3] = [b"ActualText", b"Alt", b"E"];

/// Glyph widths for one font resource, in 1/1000 text space units.
struct FontMetrics {
    two_byte: bool,
    widths: HashMap<u32, f32>,
    default_width: f32,
}

impl FontMetrics {
    fn fallback() -> Self {
        FontMetrics { two_byte: false, widths: HashMap::new(), default_width: 500.0 }
    }

    fn load(doc: &Document, font: &Dictionary) -> Self {
        let subtype = get_name(doc, font, b"Subtype").unwrap_or_default();
        if subtype == b"Type0" {
            let mut m = FontMetrics { two_byte: true, widths: HashMap::new(), default_width: 1000.0 };
            let desc = dict_get(doc, font, b"DescendantFonts")
                .and_then(|o| o.as_array().ok())
                .and_then(|a| a.first())
                .and_then(|o| resolve_dict(doc, o));
            if let Some(cid) = desc {
                if let Some(dw) = get_num(doc, cid, b"DW") {
                    m.default_width = dw;
                }
                if let Some(w) = dict_get(doc, cid, b"W").and_then(|o| o.as_array().ok()) {
                    let mut i = 0;
                    while i < w.len() {
                        let first = resolve(doc, &w[i]).as_float().unwrap_or(0.0) as u32;
                        match w.get(i + 1).map(|o| resolve(doc, o)) {
                            Some(Object::Array(ws)) => {
                                for (k, v) in ws.iter().enumerate() {
                                    m.widths.insert(first + k as u32, resolve(doc, v).as_float().unwrap_or(m.default_width));
                                }
                                i += 2;
                            }
                            Some(last) => {
                                let last = last.as_float().unwrap_or(0.0) as u32;
                                let wv = w.get(i + 2).and_then(|o| resolve(doc, o).as_float().ok()).unwrap_or(m.default_width);
                                for c in first..=last.min(first + 65535) {
                                    m.widths.insert(c, wv);
                                }
                                i += 3;
                            }
                            None => break,
                        }
                    }
                }
            }
            return m;
        }
        let mut m = FontMetrics::fallback();
        if let Some(missing) = dict_get(doc, font, b"FontDescriptor")
            .and_then(|o| o.as_dict().ok())
            .and_then(|fd| get_num(doc, fd, b"MissingWidth"))
            .filter(|w| *w > 0.0)
        {
            m.default_width = missing;
        }
        let first = get_num(doc, font, b"FirstChar").unwrap_or(0.0) as u32;
        if let Some(ws) = dict_get(doc, font, b"Widths").and_then(|o| o.as_array().ok()) {
            for (k, v) in ws.iter().enumerate() {
                if let Ok(w) = resolve(doc, v).as_float() {
                    m.widths.insert(first + k as u32, w);
                }
            }
        } else if let Some(name) = get_name(doc, font, b"BaseFont") {
            // The standard 14 fonts may omit their widths; guessing them would misplace glyphs.
            let name = String::from_utf8_lossy(name);
            m.widths.extend((0..256).filter_map(|c| Some((c, std_widths::width(&name, c)?))));
        }
        m
    }

    fn width(&self, code: u32) -> f32 {
        self.widths.get(&code).copied().unwrap_or(self.default_width)
    }

    fn codes(&self, bytes: &[u8]) -> Vec<(u32, std::ops::Range<usize>)> {
        if self.two_byte {
            bytes
                .chunks(2)
                .enumerate()
                .map(|(i, c)| (c.iter().fold(0u32, |a, &b| (a << 8) | b as u32), i * 2..i * 2 + c.len()))
                .collect()
        } else {
            bytes.iter().enumerate().map(|(i, &b)| (b as u32, i..i + 1)).collect()
        }
    }
}

#[derive(Clone, Copy)]
struct TextParams {
    font_size: f32,
    char_spacing: f32,
    word_spacing: f32,
    h_scale: f32,
    leading: f32,
    rise: f32,
}

impl Default for TextParams {
    fn default() -> Self {
        TextParams { font_size: 0.0, char_spacing: 0.0, word_spacing: 0.0, h_scale: 1.0, leading: 0.0, rise: 0.0 }
    }
}

#[derive(Clone)]
struct GState {
    ctm: Matrix,
    text: TextParams,
    font: Vec<u8>,
}

struct Redactor<'a> {
    doc: &'a mut Document,
    rects: &'a [Rect],
    stats: RedactStats,
    counter: usize,
}

fn hits(rects: &[Rect], r: &Rect) -> bool {
    rects.iter().any(|x| x.intersects(r))
}

/// A glyph is removed when a box covers a real part of it: its centre, or at least a
/// quarter of its (generous, descender-to-ascender) box. A box drawn tight under one
/// line therefore does not strip the line above just by grazing its descender zone,
/// while every glyph that is visibly under the mask still goes.
pub(super) fn glyph_hit(rects: &[Rect], g: &Rect) -> bool {
    let (cx, cy) = ((g.x0 + g.x1) / 2.0, (g.y0 + g.y1) / 2.0);
    let area = g.area();
    rects.iter().any(|x| {
        (cx >= x.x0 && cx <= x.x1 && cy >= x.y0 && cy <= x.y1)
            || x.intersection(g).is_some_and(|i| area > 0.0 && i.area() >= 0.25 * area)
    })
}

fn num(o: &Object) -> f32 {
    o.as_float().unwrap_or(0.0)
}

impl<'a> Redactor<'a> {
    fn font_metrics(&self, resources: &Dictionary, cache: &mut HashMap<Vec<u8>, FontMetrics>, name: &[u8]) {
        if cache.contains_key(name) {
            return;
        }
        let m = dict_get(self.doc, resources, b"Font")
            .and_then(|o| o.as_dict().ok())
            .and_then(|fonts| fonts.get(name).ok())
            .and_then(|o| resolve_dict(self.doc, o))
            .map(|f| FontMetrics::load(self.doc, f))
            .unwrap_or_else(FontMetrics::fallback);
        cache.insert(name.to_vec(), m);
    }

    /// Shows `elements` (strings and TJ numbers) from text matrix `tm`. Returns the rewritten
    /// TJ array when any glyph was removed, and the advanced text matrix.
    fn show(&mut self, elements: &[Object], tm: Matrix, gs: &GState, fm: &FontMetrics) -> (Option<Vec<Object>>, Matrix) {
        let tp = gs.text;
        let full = tm.then(&gs.ctm);
        let (size, th) = (tp.font_size, tp.h_scale);
        let mut x = 0.0f32;
        let mut out: Vec<Object> = Vec::new();
        let mut current: Vec<u8> = Vec::new();
        let mut removed = 0usize;
        let flush = |out: &mut Vec<Object>, cur: &mut Vec<u8>| {
            if !cur.is_empty() {
                out.push(Object::String(std::mem::take(cur), StringFormat::Hexadecimal));
            }
        };
        let push_num = |out: &mut Vec<Object>, n: f32| {
            if let Some(Object::Real(prev)) = out.last_mut() {
                *prev += n as f64;
            } else {
                out.push(Object::Real(n as f64));
            }
        };
        for el in elements {
            match el {
                Object::String(bytes, _) => {
                    for (code, range) in fm.codes(bytes) {
                        let w0 = fm.width(code) / 1000.0;
                        let spacing = tp.char_spacing + if !fm.two_byte && code == 32 { tp.word_spacing } else { 0.0 };
                        let adv = (w0 * size + spacing) * th;
                        let glyph_w = (w0 * size * th).abs().max(size.abs() * 0.25 * th);
                        let gbox = Rect::new(x, tp.rise - 0.25 * size, x + glyph_w, tp.rise + 0.9 * size);
                        if size != 0.0 && glyph_hit(self.rects, &full.apply_rect(&gbox)) {
                            removed += 1;
                            flush(&mut out, &mut current);
                            push_num(&mut out, -adv * 1000.0 / (size * th));
                        } else {
                            current.extend_from_slice(&bytes[range]);
                        }
                        x += adv;
                    }
                }
                other => {
                    let n = num(other);
                    x -= n / 1000.0 * size * th;
                    flush(&mut out, &mut current);
                    push_num(&mut out, n);
                }
            }
        }
        flush(&mut out, &mut current);
        let next = Matrix::translate(x, 0.0).then(&tm);
        self.stats.glyphs_removed += removed;
        ((removed > 0).then_some(out), next)
    }

    fn fresh_name(&mut self, prefix: &str) -> Vec<u8> {
        self.counter += 1;
        format!("{prefix}{}", self.counter).into_bytes()
    }

    /// Burns the redaction regions into a private copy of an image XObject.
    fn burn_image(&mut self, id: ObjectId, ctm: &Matrix) -> Option<ObjectId> {
        let stream = match self.doc.get_object(id).ok()? {
            Object::Stream(s) => s.clone(),
            _ => return None,
        };
        let mut img = decode_image(self.doc, &stream)?;
        let inv = ctm.inverse()?;
        let (w, h) = (img.width as f32, img.height as f32);
        let c = img.channels as usize;
        for r in self.rects {
            let uv = inv.apply_rect(r);
            let (u0, u1) = (uv.x0.clamp(0.0, 1.0), uv.x1.clamp(0.0, 1.0));
            let (v0, v1) = (uv.y0.clamp(0.0, 1.0), uv.y1.clamp(0.0, 1.0));
            if u1 <= u0 || v1 <= v0 {
                continue;
            }
            let (px0, px1) = ((u0 * w).floor() as usize, ((u1 * w).ceil() as usize).min(img.width as usize));
            let (py0, py1) = (((1.0 - v1) * h).floor() as usize, (((1.0 - v0) * h).ceil() as usize).min(img.height as usize));
            for y in py0..py1 {
                let row = y * img.width as usize * c;
                img.pixels[row + px0 * c..row + px1 * c].fill(0);
            }
        }
        let quality = img.was_jpeg.then_some(90);
        let new = image_stream(&stream.dict, &img, quality, true)?;
        Some(self.doc.add_object(new))
    }

    /// Rewrites a form XObject's content into a private copy.
    fn rewrite_form(&mut self, id: ObjectId, ctm: &Matrix, text: TextParams, depth: u8) -> Option<ObjectId> {
        let stream = match self.doc.get_object(id).ok()? {
            Object::Stream(s) => s.clone(),
            _ => return None,
        };
        let m = dict_get(self.doc, &stream.dict, b"Matrix")
            .and_then(|o| Matrix::from_operands(o.as_array().ok()?))
            .unwrap_or_default();
        let resources = dict_get(self.doc, &stream.dict, b"Resources").and_then(|o| o.as_dict().ok()).cloned().unwrap_or_default();
        let data = stream.decompressed_content().unwrap_or_else(|_| stream.content.clone());
        let ops = Content::decode(&data).ok()?.operations;
        // Boxes are placed on pdfium's rendering, which passes the text state on to a form except
        // for the horizontal scale.
        let text = TextParams { h_scale: 1.0, ..text };
        let (ops, resources) = self.process(ops, resources, m.then(ctm), text, depth + 1);
        let mut dict = stream.dict.clone();
        dict.remove(b"Filter");
        dict.remove(b"DecodeParms");
        dict.set("Resources", Object::Dictionary(resources));
        let mut s = lopdf::Stream::new(dict, Content { operations: ops }.encode().ok()?);
        let _ = s.compress();
        Some(self.doc.add_object(s))
    }

    /// Walks a content stream, returning the rewritten operations and resource dictionary.
    /// `base` and `text` are the state it starts in: a form inherits both from its caller.
    fn process(&mut self, ops: Vec<Operation>, mut resources: Dictionary, base: Matrix, text: TextParams, depth: u8) -> (Vec<Operation>, Dictionary) {
        let mut out: Vec<Operation> = Vec::with_capacity(ops.len());
        let mut stack: Vec<GState> = Vec::new();
        let mut gs = GState { ctm: base, text, font: Vec::new() };
        let (mut tm, mut tlm) = (Matrix::IDENTITY, Matrix::IDENTITY);
        let mut fonts: HashMap<Vec<u8>, FontMetrics> = HashMap::new();
        let mut path: Vec<Operation> = Vec::new();
        let mut path_pts: Vec<(f32, f32)> = Vec::new();
        let mut path_clips = false;
        let fallback = FontMetrics::fallback();
        // Where text that lost letters went in `out`.
        let mut rewritten_at: Vec<usize> = Vec::new();

        for op in ops {
            let o = &op.operands;
            match op.operator.as_str() {
                "q" => {
                    stack.push(gs.clone());
                    out.push(op);
                }
                "Q" => {
                    if let Some(prev) = stack.pop() {
                        gs = prev;
                    }
                    out.push(op);
                }
                "cm" => {
                    if let Some(m) = Matrix::from_operands(o) {
                        gs.ctm = m.then(&gs.ctm);
                    }
                    out.push(op);
                }
                "BT" => {
                    tm = Matrix::IDENTITY;
                    tlm = Matrix::IDENTITY;
                    out.push(op);
                }
                "Tf" => {
                    if let (Some(name), Some(size)) = (o.first().and_then(|n| n.as_name().ok()), o.get(1)) {
                        gs.font = name.to_vec();
                        gs.text.font_size = num(size);
                        self.font_metrics(&resources, &mut fonts, name);
                    }
                    out.push(op);
                }
                "Tc" => {
                    gs.text.char_spacing = o.first().map(num).unwrap_or(0.0);
                    out.push(op);
                }
                "Tw" => {
                    gs.text.word_spacing = o.first().map(num).unwrap_or(0.0);
                    out.push(op);
                }
                "Tz" => {
                    gs.text.h_scale = o.first().map(num).unwrap_or(100.0) / 100.0;
                    out.push(op);
                }
                "TL" => {
                    gs.text.leading = o.first().map(num).unwrap_or(0.0);
                    out.push(op);
                }
                "Ts" => {
                    gs.text.rise = o.first().map(num).unwrap_or(0.0);
                    out.push(op);
                }
                "Td" | "TD" => {
                    let (tx, ty) = (o.first().map(num).unwrap_or(0.0), o.get(1).map(num).unwrap_or(0.0));
                    if op.operator == "TD" {
                        gs.text.leading = -ty;
                    }
                    tlm = Matrix::translate(tx, ty).then(&tlm);
                    tm = tlm;
                    out.push(op);
                }
                "Tm" => {
                    if let Some(m) = Matrix::from_operands(o) {
                        tlm = m;
                        tm = m;
                    }
                    out.push(op);
                }
                "T*" => {
                    tlm = Matrix::translate(0.0, -gs.text.leading).then(&tlm);
                    tm = tlm;
                    out.push(op);
                }
                "Tj" | "TJ" | "'" | "\"" => {
                    let mut prefix: Vec<Operation> = Vec::new();
                    if op.operator == "\"" {
                        gs.text.word_spacing = o.first().map(num).unwrap_or(0.0);
                        gs.text.char_spacing = o.get(1).map(num).unwrap_or(0.0);
                        prefix.push(Operation::new("Tw", vec![o.first().cloned().unwrap_or(Object::Integer(0))]));
                        prefix.push(Operation::new("Tc", vec![o.get(1).cloned().unwrap_or(Object::Integer(0))]));
                    }
                    if op.operator == "'" || op.operator == "\"" {
                        tlm = Matrix::translate(0.0, -gs.text.leading).then(&tlm);
                        tm = tlm;
                        prefix.push(Operation::new("T*", vec![]));
                    }
                    let elements: Vec<Object> = match op.operator.as_str() {
                        "TJ" => o.first().and_then(|a| a.as_array().ok()).cloned().unwrap_or_default(),
                        "\"" => o.get(2).cloned().into_iter().collect(),
                        _ => o.first().cloned().into_iter().collect(),
                    };
                    let fm = fonts.get(&gs.font).unwrap_or(&fallback);
                    let (rewritten, next) = self.show(&elements, tm, &gs, fm);
                    tm = next;
                    match rewritten {
                        None => out.push(op),
                        Some(arr) => {
                            out.extend(prefix);
                            rewritten_at.push(out.len());
                            out.push(Operation::new("TJ", vec![Object::Array(arr)]));
                        }
                    }
                }
                "m" | "l" | "c" | "v" | "y" | "re" | "h" => {
                    let vals: Vec<f32> = o.iter().map(num).collect();
                    if op.operator == "re" && vals.len() == 4 {
                        let (x, y, w, h) = (vals[0], vals[1], vals[2], vals[3]);
                        for p in [(x, y), (x + w, y), (x, y + h), (x + w, y + h)] {
                            path_pts.push(gs.ctm.apply(p.0, p.1));
                        }
                    } else {
                        for p in vals.chunks_exact(2) {
                            path_pts.push(gs.ctm.apply(p[0], p[1]));
                        }
                    }
                    path.push(op);
                }
                "W" | "W*" => {
                    path_clips = true;
                    path.push(op);
                }
                "S" | "s" | "f" | "F" | "f*" | "B" | "B*" | "b" | "b*" | "n" => {
                    let drop = !path_clips
                        && op.operator != "n"
                        && Rect::from_points(&path_pts).is_some_and(|bb| {
                            self.rects.iter().any(|r| match bb.intersection(r) {
                                Some(i) if bb.area() > 0.0 => i.area() >= 0.5 * bb.area(),
                                Some(_) => true,
                                None => false,
                            })
                        });
                    if drop {
                        self.stats.paths_removed += 1;
                    } else {
                        out.append(&mut path);
                        out.push(op);
                    }
                    path.clear();
                    path_pts.clear();
                    path_clips = false;
                }
                "BDC" => {
                    // Marked content can repeat the text as `/ActualText` or `/Alt`.
                    let props = o.get(1).and_then(|p| match p {
                        Object::Name(n) => dict_get(self.doc, &resources, b"Properties").and_then(|d| d.as_dict().ok()).and_then(|d| dict_get(self.doc, d, n)?.as_dict().ok()),
                        p => p.as_dict().ok(),
                    });
                    if props.is_some_and(|d| REPLACEMENT_TEXT.iter().any(|k| d.has(k))) {
                        out.push(Operation::new("BMC", o.first().cloned().into_iter().collect()));
                    } else {
                        out.push(op);
                    }
                }
                "BI" => {
                    let unit = gs.ctm.apply_rect(&Rect::new(0.0, 0.0, 1.0, 1.0));
                    if hits(self.rects, &unit) {
                        self.stats.images_removed += 1;
                    } else {
                        out.push(op);
                    }
                }
                "Do" => {
                    let Some(name) = o.first().and_then(|n| n.as_name().ok()).map(|n| n.to_vec()) else {
                        out.push(op);
                        continue;
                    };
                    let Some(id) = content::xobject_id(self.doc, &resources, &name) else {
                        out.push(op);
                        continue;
                    };
                    let subtype = match self.doc.get_object(id) {
                        Ok(Object::Stream(s)) => get_name(self.doc, &s.dict, b"Subtype").map(|n| n.to_vec()),
                        _ => None,
                    };
                    match subtype.as_deref() {
                        Some(b"Image") => {
                            let unit = gs.ctm.apply_rect(&Rect::new(0.0, 0.0, 1.0, 1.0));
                            if !hits(self.rects, &unit) {
                                out.push(op);
                            } else if let Some(new_id) = self.burn_image(id, &gs.ctm) {
                                self.stats.images_burned += 1;
                                let n = self.fresh_name("AnvRedImg");
                                content::add_xobject(self.doc, &mut resources, &n, new_id);
                                out.push(Operation::new("Do", vec![Object::Name(n)]));
                            } else {
                                self.stats.images_removed += 1;
                            }
                        }
                        Some(b"Form") if depth < 8 => {
                            let bbox = match self.doc.get_object(id) {
                                Ok(Object::Stream(s)) => dict_get(self.doc, &s.dict, b"BBox").and_then(|b| content::obj_to_rect(self.doc, b)),
                                _ => None,
                            };
                            let m = match self.doc.get_object(id) {
                                Ok(Object::Stream(s)) => dict_get(self.doc, &s.dict, b"Matrix").and_then(|o| Matrix::from_operands(o.as_array().ok()?)),
                                _ => None,
                            }
                            .unwrap_or_default();
                            let touches = bbox.map(|b| hits(self.rects, &m.then(&gs.ctm).apply_rect(&b))).unwrap_or(true);
                            if !touches {
                                out.push(op);
                            } else if let Some(new_id) = self.rewrite_form(id, &gs.ctm, gs.text, depth) {
                                let n = self.fresh_name("AnvRedFrm");
                                content::add_xobject(self.doc, &mut resources, &n, new_id);
                                out.push(Operation::new("Do", vec![Object::Name(n)]));
                            } else {
                                self.stats.images_removed += 1;
                            }
                        }
                        _ => out.push(op),
                    }
                }
                _ => out.push(op),
            }
        }
        // Unlink XObjects this content no longer draws (e.g. the unburned original image),
        // so pruning removes them from the file.
        let used: std::collections::HashSet<Vec<u8>> = out
            .iter()
            .filter(|op| op.operator == "Do")
            .filter_map(|op| op.operands.first()?.as_name().ok().map(|n| n.to_vec()))
            .collect();
        if let Some(xobjects) = dict_get(self.doc, &resources, b"XObject").and_then(|o| o.as_dict().ok()).cloned() {
            let mut kept = Dictionary::new();
            for (k, v) in xobjects.iter() {
                if used.contains(k) {
                    kept.set(k.clone(), v.clone());
                }
            }
            resources.set("XObject", Object::Dictionary(kept));
        }
        if let Some(props) = dict_get(self.doc, &resources, b"Properties").and_then(|o| o.as_dict().ok()) {
            let kept: Dictionary = props
                .iter()
                .filter(|(_, v)| !resolve_dict(self.doc, v).is_some_and(|d| REPLACEMENT_TEXT.iter().any(|k| d.has(k))))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            resources.set("Properties", Object::Dictionary(kept));
        }
        forget_widths(&mut out, &rewritten_at);
        (out, resources)
    }
}

/// Drops the space and the position of removed text wherever nothing after it depends on them.
/// Both follow from the widths of the letters, which can be enough to tell digits apart.
fn forget_widths(ops: &mut Vec<Operation>, rewritten: &[usize]) {
    // Going backwards: whether the text position is set anew before anything is shown, whether
    // that is independent of the current one, and whether text was dropped since.
    let (mut moved, mut reset, mut dropped) = (true, true, false);
    let mut gone: HashSet<usize> = HashSet::new();
    for i in (0..ops.len()).rev() {
        match ops[i].operator.as_str() {
            "BT" | "ET" => (moved, reset, dropped) = (true, true, false),
            "Tm" | "Td" | "T*" if reset && dropped => drop(gone.insert(i)),
            "Tm" => (moved, reset) = (true, true),
            "Td" | "TD" | "T*" => moved = true,
            "TJ" if moved && rewritten.binary_search(&i).is_ok() => {
                let Some(Object::Array(items)) = ops[i].operands.first_mut() else { continue };
                while items.last().is_some_and(|o| !matches!(o, Object::String(..))) {
                    items.pop();
                }
                if items.is_empty() {
                    gone.insert(i);
                    dropped = true;
                } else {
                    (moved, reset, dropped) = (false, false, false);
                }
            }
            "Tj" | "TJ" => (moved, reset, dropped) = (false, false, false),
            "'" | "\"" => (moved, reset, dropped) = (true, false, false),
            _ => {}
        }
    }
    let mut i = 0;
    ops.retain(|_| {
        i += 1;
        !gone.contains(&(i - 1))
    });
}

/// Destructively redacts `rects` (user space) on one page and paints black masks.
pub fn redact_page(doc: &mut Document, page_id: ObjectId, rects: &[Rect]) -> Result<RedactStats, String> {
    if rects.is_empty() {
        return Ok(RedactStats::default());
    }
    let ops = content::page_operations(doc, page_id).map_err(|e| format!("cannot parse page content: {e}"))?.operations;
    let resources = content::page_resources(doc, page_id);
    let mut r = Redactor { doc, rects, stats: RedactStats::default(), counter: 0 };
    let (ops, resources) = r.process(ops, resources, Matrix::IDENTITY, TextParams::default(), 0);
    let mut stats = r.stats;

    // Closed in full, or the masks would be drawn at whatever scale the page left behind.
    let (open, extra) = content::unbalanced(&ops);
    let mut data = b"q\n".repeat(1 + extra);
    data.extend(Content { operations: ops }.encode().map_err(|e| e.to_string())?);
    data.push(b'\n');
    data.extend(b"Q\n".repeat(1 + open));
    data.extend_from_slice(b"q 0 0 0 rg\n");
    for rect in rects {
        data.extend(format!("{:.3} {:.3} {:.3} {:.3} re f\n", rect.x0, rect.y0, rect.width(), rect.height()).into_bytes());
    }
    data.extend_from_slice(b"Q\n");
    content::set_page_content(doc, page_id, data).map_err(|e| e.to_string())?;

    // Annotations covering redacted regions (links, form fields with values, notes).
    let annots: Vec<Object> = match doc.get_dictionary(page_id).ok().and_then(|d| d.get(b"Annots").ok()) {
        Some(o) => resolve(doc, o).as_array().cloned().unwrap_or_default(),
        None => vec![],
    };
    let kept: Vec<Object> = annots
        .iter()
        .filter(|a| {
            let rect = resolve_dict(doc, a).and_then(|d| d.get(b"Rect").ok()).and_then(|r| content::obj_to_rect(doc, r));
            !rect.is_some_and(|r| hits(rects, &r))
        })
        .cloned()
        .collect();
    stats.annotations_removed = annots.len() - kept.len();
    let page = doc.get_dictionary_mut(page_id).map_err(|e| e.to_string())?;
    page.set("Resources", Object::Dictionary(resources));
    page.remove(b"Thumb");
    if stats.annotations_removed > 0 {
        page.set("Annots", Object::Array(kept));
    }
    Ok(stats)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::geom::{norm_rect_to_user, NormRect};
    use crate::pdf::testutil::{image_pdf, page_texts, text_pdf_at};

    fn save(doc: &mut Document) -> Vec<u8> {
        doc.prune_objects();
        let mut buf = Vec::new();
        doc.save_to(&mut buf).unwrap();
        buf
    }

    #[test]
    fn box_grazing_a_line_keeps_it() {
        // 20pt text at baseline 700: glyph boxes span y 695..718. A box ending at 697
        // only touches the descender zone, so nothing goes; one reaching 706 does.
        let mut doc = text_pdf_at("PUBLIC SECRET", 72.0, 700.0, 20.0);
        let page = *doc.get_pages().get(&1).unwrap();
        let stats = redact_page(&mut doc, page, &[Rect::new(60.0, 660.0, 400.0, 697.0)]).unwrap();
        assert_eq!(stats.glyphs_removed, 0);
        let stats = redact_page(&mut doc, page, &[Rect::new(60.0, 660.0, 400.0, 706.0)]).unwrap();
        assert_eq!(stats.glyphs_removed, 13);
    }

    #[test]
    fn strips_only_glyphs_inside_the_box() {
        // "PUBLIC SECRET" at (72,700) in 20pt Helvetica-like widths (500/1000 em -> 10pt/glyph).
        let mut doc = text_pdf_at("PUBLIC SECRET", 72.0, 700.0, 20.0);
        let page = *doc.get_pages().get(&1).unwrap();
        // Cover x 142..212 (glyphs 7..13 = "SECRET").
        let stats = redact_page(&mut doc, page, &[Rect::new(143.0, 690.0, 215.0, 725.0)]).unwrap();
        assert_eq!(stats.glyphs_removed, 6);
        let buf = save(&mut doc);
        let reloaded = Document::load_mem(&buf).unwrap();
        let text = page_texts(&reloaded).join("");
        assert!(text.contains("PUBLIC"), "{text}");
        assert!(!text.contains("SECRET") && !text.contains("SEC"), "{text}");
        assert!(!String::from_utf8_lossy(&buf).contains("SECRET"));
        // Mask is painted.
        let content = String::from_utf8_lossy(&reloaded.get_page_content(*reloaded.get_pages().get(&1).unwrap())).to_string();
        assert!(content.contains("0 0 0 rg") && content.contains("re f"), "{content}");
    }

    #[test]
    fn removed_text_leaves_no_widths_behind() {
        let mut doc = text_pdf_at("x", 72.0, 700.0, 20.0);
        let page = *doc.get_pages().get(&1).unwrap();
        let text = "BT /F1 20 Tf 1 0 0 1 72 700 Tm (1) Tj 1 0 0 1 91.5 700 Tm (W) Tj 1 0 0 1 300 700 Tm (stays) Tj 0 -300 Td (low) Tj ET";
        content::set_page_content(&mut doc, page, text.as_bytes().to_vec()).unwrap();
        let stats = redact_page(&mut doc, page, &[Rect::new(60.0, 690.0, 200.0, 725.0)]).unwrap();
        assert_eq!(stats.glyphs_removed, 2);
        let ops = Content::decode(&doc.get_page_content(page)).unwrap().operations;
        let names: Vec<&str> = ops.iter().map(|o| o.operator.as_str()).filter(|o| o.starts_with('T') || *o == "BT").collect();
        assert_eq!(names, ["BT", "Tf", "Tm", "Tj", "Td", "Tj"]);
        // Text in the middle of a line still holds the place of what follows it.
        content::set_page_content(&mut doc, page, b"BT /F1 20 Tf 72 700 Td (12) Tj (stays) Tj ET".to_vec()).unwrap();
        redact_page(&mut doc, page, &[Rect::new(60.0, 690.0, 93.0, 725.0)]).unwrap();
        let ops = Content::decode(&doc.get_page_content(page)).unwrap().operations;
        assert_eq!(ops.iter().filter(|o| o.operator == "TJ").count(), 1);
    }

    #[test]
    fn standard_fonts_without_widths_are_measured_correctly() {
        // Helvetica 20pt: "iiiiiiiiii" is 44.4pt wide, not the 100pt a guessed width gives.
        let mut doc = text_pdf_at("iiiiiiiiiiSECRET", 72.0, 700.0, 20.0);
        crate::pdf::testutil::drop_widths(&mut doc);
        let page = *doc.get_pages().get(&1).unwrap();
        redact_page(&mut doc, page, &[Rect::new(116.4, 690.0, 220.0, 725.0)]).unwrap();
        assert_eq!(page_texts(&doc), vec!["iiiiiiiiii"]);
    }

    #[test]
    fn forms_inherit_letter_spacing_but_not_scale() {
        // 500-unit glyphs at 20pt with 10pt spacing: "AAAA" ends at 72 + 4 * 20 = 152.
        let mut doc = text_pdf_at("AAAASECRET", 72.0, 700.0, 20.0);
        let page = *doc.get_pages().get(&1).unwrap();
        let res = content::page_resources(&doc, page);
        let dict = lopdf::dictionary! { "Type" => "XObject", "Subtype" => "Form", "BBox" => vec![0.into(), 0.into(), 612.into(), 792.into()], "Resources" => res };
        let form = doc.add_object(lopdf::Stream::new(dict, doc.get_page_content(page)));
        content::set_page_content(&mut doc, page, b"10 Tc 50 Tz /Fm Do".to_vec()).unwrap();
        doc.get_dictionary_mut(page).unwrap().set("Resources", lopdf::dictionary! { "XObject" => lopdf::dictionary! { "Fm" => form } });
        redact_page(&mut doc, page, &[Rect::new(152.0, 690.0, 280.0, 725.0)]).unwrap();
        doc.prune_objects();
        let shown: String = doc.objects.values().filter_map(|o| o.as_stream().ok()).filter_map(|s| s.decompressed_content().or_else(|_| Ok::<_, lopdf::Error>(s.content.clone())).ok()).map(|b| String::from_utf8_lossy(&b).to_string()).collect();
        assert!(shown.contains("<41414141>"), "{shown}");
        assert!(!shown.contains("53") && !shown.contains("SECRET"), "{shown}");
    }

    #[test]
    fn replacement_text_is_dropped() {
        let mut doc = text_pdf_at("SECRET", 72.0, 700.0, 20.0);
        let page = *doc.get_pages().get(&1).unwrap();
        let mut data = b"/Span <</ActualText (SECRET)>> BDC\n".to_vec();
        data.extend(doc.get_page_content(page));
        data.extend_from_slice(b"\nEMC\n/P /MC0 BDC EMC\n");
        content::set_page_content(&mut doc, page, data).unwrap();
        let mut res = content::page_resources(&doc, page);
        res.set("Properties", lopdf::dictionary! { "MC0" => lopdf::dictionary! { "Alt" => Object::string_literal("SECRET") } });
        doc.get_dictionary_mut(page).unwrap().set("Resources", res);
        redact_page(&mut doc, page, &[Rect::new(60.0, 690.0, 215.0, 725.0)]).unwrap();
        let content = String::from_utf8_lossy(&doc.get_page_content(page)).to_string();
        assert!(!content.contains("SECRET") && content.contains("BMC"), "{content}");
        assert!(!String::from_utf8_lossy(&save(&mut doc)).contains("SECRET"));
    }

    #[test]
    fn leaves_text_outside_boxes_untouched() {
        let mut doc = text_pdf_at("KEEP", 72.0, 700.0, 20.0);
        let page = *doc.get_pages().get(&1).unwrap();
        let stats = redact_page(&mut doc, page, &[Rect::new(300.0, 100.0, 400.0, 200.0)]).unwrap();
        assert_eq!(stats.glyphs_removed, 0);
        assert_eq!(page_texts(&doc), vec!["KEEP"]);
    }

    #[test]
    fn normalized_boxes_map_through_page_rotation() {
        let mut doc = text_pdf_at("SECRET", 72.0, 700.0, 20.0);
        let page = *doc.get_pages().get(&1).unwrap();
        let bx = content::page_box(&doc, page);
        // In the unrotated display frame the text sits near the top-left corner.
        let r = norm_rect_to_user(&bx, 0, &NormRect { x: 0.1, y: 0.08, w: 0.3, h: 0.06 });
        let stats = redact_page(&mut doc, page, &[r]).unwrap();
        assert_eq!(stats.glyphs_removed, 6);
    }

    #[test]
    fn burns_pixels_of_intersecting_images() {
        let mut doc = image_pdf(100, 100, 144.0);
        let page = *doc.get_pages().get(&1).unwrap();
        // Image occupies 72..216 x 500..644; redact its left half.
        let stats = redact_page(&mut doc, page, &[Rect::new(60.0, 490.0, 144.0, 660.0)]).unwrap();
        assert_eq!(stats.images_burned, 1);
        let img = doc
            .objects
            .values()
            .filter_map(|o| match o {
                Object::Stream(s) if s.dict.get(b"Subtype").and_then(|t| t.as_name()).ok() == Some(b"Image") => decode_image(&doc, s),
                _ => None,
            })
            .find(|i| i.pixels[0] == 0)
            .expect("burned copy");
        // Left column black, right column untouched (test image is never pure black).
        assert_eq!(&img.pixels[0..3], &[0, 0, 0]);
        let right = (99 * 3) as usize;
        assert_ne!(&img.pixels[right..right + 3], &[0, 0, 0]);
        // Original image is unreferenced and pruned.
        let buf = save(&mut doc);
        let reloaded = Document::load_mem(&buf).unwrap();
        let images = reloaded.objects.values().filter(|o| matches!(o, Object::Stream(s) if s.dict.get(b"Subtype").and_then(|t| t.as_name()).ok() == Some(b"Image"))).count();
        assert_eq!(images, 1);
    }

    #[test]
    fn removes_vector_paths_inside_the_box() {
        let mut doc = text_pdf_at("X", 72.0, 700.0, 12.0);
        let page = *doc.get_pages().get(&1).unwrap();
        let mut data = doc.get_page_content(page);
        data.extend_from_slice(b"\n0 0 1 rg 300 300 20 20 re f\n0 0 1 rg 0 0 612 792 re f\n");
        content::set_page_content(&mut doc, page, data).unwrap();
        let stats = redact_page(&mut doc, page, &[Rect::new(290.0, 290.0, 330.0, 330.0)]).unwrap();
        assert_eq!(stats.paths_removed, 1, "small square removed, background kept");
    }
}
