//! Comparing two documents page by page. Reads both, changes neither.
//!
//! 1. Every page is read: its words with their places, and a coarse picture for scans.
//! 2. Pages are aligned, so that an inserted page is one difference and not a shift of all
//!    pages after it.
//! 3. The words of paired pages are compared. Text that only flowed on to the next page, or
//!    moved on its own page, is not a change.
//! 4. Paired pages are rendered and compared as pictures, leaving out the words that step 3
//!    already dealt with. Scans have no words, so all of them is compared this way.

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use image::RgbImage;
use pdfium_render::prelude::*;
use rayon::prelude::*;
use serde::Serialize;

use super::geom::{norm_rotation, user_rect_to_norm, NormRect, Rect};
use super::register::{strokes, Ink, Placement};
use super::{renderer, search};

/// One of the two documents.
pub struct Side<'a> {
    pub bytes: &'a [u8],
    pub password: Option<&'a str>,
    /// Visible box and rotation of each page.
    pub pages: Vec<(Rect, i32)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ChangeKind {
    Text,
    Visual,
}

/// One difference, with its places on the displayed pages.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Change {
    pub kind: ChangeKind,
    pub before: String,
    pub after: String,
    pub a: Vec<NormRect>,
    pub b: Vec<NormRect>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RowKind {
    Same,
    Changed,
    Added,
    Removed,
    /// The page is at another place in the order.
    Moved,
}

/// A page of either document next to its counterpart, by zero-based page index.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    pub kind: RowKind,
    pub a: Option<u32>,
    pub b: Option<u32>,
    pub changes: Vec<Change>,
    /// The displayed size of the page is different.
    pub resized: bool,
    /// The words are the same but some stand elsewhere on the page.
    pub shifted: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub rows: Vec<Row>,
    /// The files are the same byte for byte.
    pub same_file: bool,
}

const CANCELLED: &str = "cancelled";

/// A word as compared, with its places in points on the displayed page.
#[derive(Debug, Clone)]
struct Word {
    key: String,
    text: String,
    rects: Vec<Rect>,
}

#[derive(Default)]
struct Page {
    w: f32,
    h: f32,
    words: Vec<Word>,
    /// Hashes of neighbouring words, sorted.
    pairs: Vec<u64>,
    /// Hashes of the single words, sorted.
    singles: Vec<u64>,
    ink: Option<Vec<u8>>,
    rotation: i32,
    /// Degrees this page is turned clockwise to stand like the page it is compared with.
    turn: i32,
}

impl Page {
    /// Too little text to recognize the page by.
    fn textless(&self) -> bool {
        self.words.len() < 5
    }

    /// Whether there is nothing to see on it either.
    fn blank(&self) -> bool {
        self.words.is_empty() && self.ink.as_ref().is_some_and(|i| i.iter().map(|&v| v as u32).sum::<u32>() < 200)
    }

    fn turn_like(&mut self, other: &Page) {
        self.turn = norm_rotation((other.rotation - self.rotation) as i64);
        if self.turn == 0 {
            return;
        }
        for r in self.words.iter_mut().flat_map(|w| &mut w.rects) {
            let n = turn(&NormRect { x: r.x0 / self.w, y: r.y0 / self.h, w: r.width() / self.w, h: r.height() / self.h }, self.turn);
            let (w, h) = if self.turn % 180 == 0 { (self.w, self.h) } else { (self.h, self.w) };
            *r = to_points(&n, w, h);
        }
        if self.turn % 180 != 0 {
            std::mem::swap(&mut self.w, &mut self.h);
        }
    }
}

/// Turns a place on a page clockwise together with the page.
fn turn(r: &NormRect, degrees: i32) -> NormRect {
    (0..norm_rotation(degrees as i64) / 90).fold(*r, |r, _| NormRect { x: 1.0 - r.y - r.h, y: r.x, w: r.h, h: r.w })
}

pub fn compare(a: &Side, b: &Side, progress: &(dyn Fn(&str, usize, usize) + Sync), abort: &AtomicBool) -> Result<Report, String> {
    if a.bytes == b.bytes {
        let rows = (0..a.pages.len() as u32).map(|i| Row { kind: RowKind::Same, a: Some(i), b: Some(i), changes: vec![], resized: false, shifted: false }).collect();
        return Ok(Report { rows, same_file: true });
    }
    let total = a.pages.len() + b.pages.len();
    let done = AtomicUsize::new(0);
    let step = |stage: &str, total: usize| progress(stage, done.fetch_add(1, Ordering::Relaxed) + 1, total);
    progress("read", 0, total);
    let mut pa = read_pages(a, &|| step("read", total), abort)?;
    let mut pb = read_pages(b, &|| step("read", total), abort)?;
    if pa.iter().chain(&pb).any(Page::textless) {
        done.store(0, Ordering::Relaxed);
        progress("look", 0, total);
        read_ink(a, &mut pa, &|| step("look", total), abort)?;
        read_ink(b, &mut pb, &|| step("look", total), abort)?;
    }
    let mut rows = align(&pa, &pb, abort)?;

    for (i, j) in rows.iter().filter_map(|r| Some((r.a? as usize, r.b? as usize))) {
        pb[j].turn_like(&pa[i]);
    }
    let mut texts: Vec<Option<TextDiff>> = rows
        .par_iter()
        .map(|r| {
            let (p, q) = (&pa[r.a? as usize], &pb[r.b? as usize]);
            // The text of one page and a scan of it have no words to compare.
            let scan = (p.words.is_empty() && !p.blank()) || (q.words.is_empty() && !q.blank());
            Some(match q.turn {
                _ if scan => TextDiff::default(),
                0 => TextDiff::new(&p.words, &q.words),
                _ => TextDiff::by_place(&p.words, &q.words),
            })
        })
        .collect();
    forget_flow(&rows, &mut texts, &pa, &pb);

    let paired = texts.iter().flatten().count();
    done.store(0, Ordering::Relaxed);
    progress("compare", 0, paired);
    const CHUNK: usize = 4;
    rows.par_chunks_mut(CHUNK).zip(texts.par_chunks(CHUNK)).try_for_each(|(rows, texts)| {
        let pdfium = renderer::pdfium()?;
        let (da, db) = (load(pdfium, a)?, load(pdfium, b)?);
        for (row, text) in rows.iter_mut().zip(texts) {
            let (Some(text), Some(i), Some(j)) = (text, row.a, row.b) else { continue };
            if abort.load(Ordering::Relaxed) {
                return Err(CANCELLED.to_string());
            }
            let (p, q) = (&pa[i as usize], &pb[j as usize]);
            row.resized = q.turn != 0 || (p.w - q.w).abs() > 2.0 || (p.h - q.h).abs() > 2.0;
            row.shifted = text.shifted(&p.words, &q.words);
            row.changes = text.changes(p, q);
            row.changes.extend(visual_changes(&da, &db, (i, j), (p, q), text)?);
            if q.turn != 0 {
                row.changes.iter_mut().flat_map(|c| &mut c.b).for_each(|r| *r = turn(r, -q.turn));
            }
            let place = |c: &Change| c.a.first().or(c.b.first()).map_or(0.0, |r| r.y);
            row.changes.sort_by(|x, y| place(x).total_cmp(&place(y)));
            if row.kind == RowKind::Same && (row.resized || !row.changes.is_empty()) {
                row.kind = RowKind::Changed;
            }
            step("compare", paired);
        }
        Ok(())
    })?;
    Ok(Report { rows, same_file: false })
}

pub fn is_cancelled(e: &str) -> bool {
    e == CANCELLED
}

fn load<'a>(pdfium: &'a Pdfium, side: &Side<'a>) -> Result<PdfDocument<'a>, String> {
    pdfium.load_pdf_from_byte_slice(side.bytes, side.password).map_err(|e| e.to_string())
}

/// Runs `f` for every page on the rayon pool; each worker opens its own document handle.
fn each_page<T: Send>(side: &Side, count: usize, abort: &AtomicBool, f: impl Fn(&PdfPage, usize) -> Result<T, String> + Sync) -> Result<Vec<T>, String> {
    const CHUNK: usize = 8;
    let pdfium = renderer::pdfium()?;
    let starts: Vec<usize> = (0..count).step_by(CHUNK).collect();
    let chunks = starts
        .into_par_iter()
        .map(|start| {
            let doc = load(pdfium, side)?;
            (start..(start + CHUNK).min(count))
                .map(|i| {
                    if abort.load(Ordering::Relaxed) {
                        return Err(CANCELLED.to_string());
                    }
                    f(&doc.pages().get(i as PdfPageIndex).map_err(|e| e.to_string())?, i)
                })
                .collect::<Result<Vec<T>, String>>()
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(chunks.into_iter().flatten().collect())
}

fn read_pages(side: &Side, step: &(dyn Fn() + Sync), abort: &AtomicBool) -> Result<Vec<Page>, String> {
    each_page(side, side.pages.len(), abort, |page, i| {
        let (bbox, rotation) = &side.pages[i];
        let odd = rotation % 180 != 0;
        let (w, h) = if odd { (bbox.height(), bbox.width()) } else { (bbox.width(), bbox.height()) };
        let text = page.text().map_err(|e| e.to_string())?;
        let all = text.chars();
        let chars: Vec<(char, Option<Rect>)> = all
            .iter()
            .map(|c| {
                let ch = c.unicode_char().filter(|&c| c != '\0').unwrap_or('\u{fffd}');
                let rect = if ch.is_whitespace() { None } else { search::char_rect(&c) };
                (ch, rect.map(|r| to_points(&user_rect_to_norm(bbox, *rotation, &r), w, h)))
            })
            .collect();
        let words = words(&chars);
        let mut singles: Vec<u64> = words.iter().map(|w| hash(&w.key)).collect();
        singles.sort_unstable();
        let pairs = pairs(&words);
        step();
        Ok(Page { w, h, words, pairs, singles, ink: None, rotation: *rotation, turn: 0 })
    })
}

fn to_points(r: &NormRect, w: f32, h: f32) -> Rect {
    Rect::new(r.x * w, r.y * h, (r.x + r.w) * w, (r.y + r.h) * h)
}

fn to_norm(r: &Rect, p: &Page) -> NormRect {
    NormRect { x: r.x0 / p.w, y: r.y0 / p.h, w: r.width() / p.w, h: r.height() / p.h }
}

/// Splits a page's characters into words. A word hyphenated at a line end is one word.
fn words(chars: &[(char, Option<Rect>)]) -> Vec<Word> {
    let mut out: Vec<Word> = Vec::new();
    let mut open = false;
    let mut hyphen = false;
    let (mut seen, mut unmapped) = (0, 0);
    for &(c, rect) in chars {
        if c.is_whitespace() {
            open &= hyphen;
            continue;
        }
        if matches!(c, '\u{2}' | '\u{ad}' | '\u{fffe}') {
            hyphen = true;
            continue;
        }
        if matches!(c, '\u{200b}'..='\u{200d}' | '\u{feff}') {
            continue;
        }
        hyphen = false;
        seen += 1;
        unmapped += (c == '\u{fffd}' || ('\u{e000}'..='\u{f8ff}').contains(&c)) as usize;
        if !open {
            out.push(Word { key: String::new(), text: String::new(), rects: vec![] });
            open = true;
        }
        let word = out.last_mut().expect("just added");
        match c {
            '\u{fb00}' => word.text.push_str("ff"),
            '\u{fb01}' => word.text.push_str("fi"),
            '\u{fb02}' => word.text.push_str("fl"),
            '\u{fb03}' => word.text.push_str("ffi"),
            '\u{fb04}' => word.text.push_str("ffl"),
            c => word.text.push(c),
        }
        if let Some(r) = rect {
            join(&mut word.rects, r, 1.0, true);
        }
    }
    // Text that does not map to characters says nothing; the page counts as a picture.
    if unmapped * 3 >= seen.max(1) {
        return vec![];
    }
    for w in &mut out {
        // A hyphen at a line end is not told apart from one inside the word.
        w.key = w.text.chars().filter(|c| !matches!(c, '-' | '\u{2010}' | '\u{2011}')).collect();
        if w.key.is_empty() {
            w.key = w.text.clone();
        }
    }
    out.retain(|w| !w.rects.is_empty());
    out
}

/// Adds a box to a list, extending the last one when it continues the same line, or the same
/// column for the letters of upright text on a turned page.
fn join(rects: &mut Vec<Rect>, r: Rect, gap: f32, columns: bool) {
    if let Some(last) = rects.last_mut() {
        let (h, w) = (last.height().max(r.height()), last.width().max(r.width()));
        let (over_y, over_x) = (last.y1.min(r.y1) - last.y0.max(r.y0), last.x1.min(r.x1) - last.x0.max(r.x0));
        let line = over_y > 0.4 * last.height().min(r.height()) && -over_x < gap * h;
        let column = columns && over_x > 0.4 * last.width().min(r.width()) && -over_y < 0.5 * gap * w;
        if line || column {
            *last = last.union(&r);
            return;
        }
    }
    rects.push(r);
}

fn hash(v: impl Hash) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    v.hash(&mut h);
    h.finish()
}

fn pairs(words: &[Word]) -> Vec<u64> {
    let mut out: Vec<u64> = match words {
        [one] => vec![hash(&one.key)],
        _ => words.windows(2).map(|w| hash((&w[0].key, &w[1].key))).collect(),
    };
    out.sort_unstable();
    out
}

const INK_W: usize = 48;
const INK_H: usize = 66;

/// A coarse, slightly blurred picture of how dark each part of the page is.
fn read_ink(side: &Side, pages: &mut [Page], step: &(dyn Fn() + Sync), abort: &AtomicBool) -> Result<(), String> {
    let inks = each_page(side, pages.len(), abort, |page, _| {
        let cfg = PdfRenderConfig::new().set_target_size((INK_W * 4) as Pixels, (INK_H * 4) as Pixels).render_form_data(true).render_annotations(true);
        let img = page.render_with_config(&cfg).and_then(|b| b.as_image()).map_err(|e| e.to_string())?.to_luma8();
        let (w, h) = (img.width() as usize, img.height() as usize);
        let paper = percentile(img.as_raw(), 0.9).max(64) as u32;
        let (mut sum, mut n) = (vec![0u32; INK_W * INK_H], vec![0u32; INK_W * INK_H]);
        for (x, y, p) in img.enumerate_pixels() {
            let i = (y as usize * INK_H / h) * INK_W + x as usize * INK_W / w;
            sum[i] += 255 - (p[0] as u32 * 255 / paper).min(255);
            n[i] += 1;
        }
        let plain: Vec<u32> = sum.iter().zip(&n).map(|(s, n)| s / n.max(&1)).collect();
        // Paper that is grey or fades towards the edges is no ink.
        let cell = |x: usize, y: usize| {
            let around = (y.saturating_sub(4)..(y + 5).min(INK_H)).flat_map(|v| plain[v * INK_W + x.saturating_sub(4)..v * INK_W + (x + 5).min(INK_W)].iter());
            plain[y * INK_W + x] - around.min().map_or(0, |&v| v.min(40))
        };
        let mut ink = vec![0u8; INK_W * INK_H];
        for y in 0..INK_H {
            for x in 0..INK_W {
                let (mut s, mut k) = (0, 0);
                for v in y.saturating_sub(1)..(y + 2).min(INK_H) {
                    for u in x.saturating_sub(1)..(x + 2).min(INK_W) {
                        s += cell(u, v);
                        k += 1;
                    }
                }
                ink[y * INK_W + x] = (s / k) as u8;
            }
        }
        step();
        Ok(ink)
    })?;
    for (p, ink) in pages.iter_mut().zip(inks) {
        p.ink = Some(ink);
    }
    Ok(())
}

fn percentile(luma: &[u8], at: f32) -> u8 {
    let mut counts = [0usize; 256];
    luma.iter().for_each(|&v| counts[v as usize] += 1);
    let mut left = (luma.len() as f32 * at) as usize;
    for (v, &n) in counts.iter().enumerate() {
        if n > left {
            return v as u8;
        }
        left -= n;
    }
    255
}

/// Share of neighbouring words two pages have in common (0..1).
fn text_likeness(a: &[u64], b: &[u64]) -> f32 {
    let (mut i, mut j, mut same) = (0, 0, 0);
    while i < a.len() && j < b.len() {
        match a[i].cmp(&b[j]) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => (i, j, same) = (i + 1, j + 1, same + 1),
        }
    }
    2.0 * same as f32 / (a.len() + b.len()).max(1) as f32
}

fn ink_likeness(a: &[u8], b: &[u8]) -> f32 {
    // One scan may be paler than the other.
    let total = |v: &[u8]| v.iter().map(|&x| x as f32).sum::<f32>().max(1.0);
    let paler = (total(a) / total(b)).clamp(0.4, 2.5);
    let (a, b) = (a.iter().map(|&x| x as f32 * (1.0 / paler).max(1.0)), b.iter().map(|&x| x as f32 * paler.max(1.0)));
    let (diff, max) = a.zip(b).fold((0.0, 0.0), |(d, m), (x, y)| (d + (x - y).abs(), m + x.max(y)));
    // Two empty pages are alike.
    if max < 200.0 { 1.0 } else { 1.0 - diff / max }
}

/// How much two pages look like versions of one page, 0 when they do not.
fn likeness(a: &Page, b: &Page) -> f32 {
    let s = if !a.textless() && !b.textless() {
        // The words of a turned page may be listed in another order.
        let turned = if a.rotation != b.rotation { text_likeness(&a.singles, &b.singles) - 0.6 } else { 0.0 };
        (text_likeness(&a.pairs, &b.pairs) - 0.12).max(turned)
    } else {
        let ink = match (&a.ink, &b.ink) {
            (Some(x), Some(y)) => ink_likeness(x, y),
            _ => 0.0,
        };
        // The few words of a title page say more than its layout.
        let few = if a.words.is_empty() && b.words.is_empty() { ink } else { 0.6 * ink + 0.4 * text_likeness(&a.pairs, &b.pairs) };
        few - 0.4
    };
    s.max(0.0)
}

/// Pairs the pages of both documents in order, for the greatest total likeness.
fn align(a: &[Page], b: &[Page], abort: &AtomicBool) -> Result<Vec<Row>, String> {
    let same = |p: &Page, q: &Page| !p.textless() && p.words.len() == q.words.len() && p.words.iter().zip(&q.words).all(|(x, y)| x.key == y.key);
    let head = a.iter().zip(b).take_while(|(p, q)| same(p, q)).count();
    let tail = a[head..].iter().rev().zip(b[head..].iter().rev()).take_while(|(p, q)| same(p, q)).count();
    let (ma, mb) = (&a[head..a.len() - tail], &b[head..b.len() - tail]);
    let (n, m) = (ma.len(), mb.len());

    // Very long documents are only compared near the diagonal.
    let band = if n * m > 6_000_000 { n.abs_diff(m) + 150 } else { usize::MAX };
    let near = |i: usize, j: usize| band == usize::MAX || (i * m.max(1) / n.max(1)).abs_diff(j) <= band;
    let scores: Vec<Vec<f32>> = (0..n)
        .into_par_iter()
        .map(|i| if abort.load(Ordering::Relaxed) { vec![] } else { (0..m).map(|j| if near(i, j) { likeness(&ma[i], &mb[j]) } else { 0.0 }).collect() })
        .collect();
    if abort.load(Ordering::Relaxed) {
        return Err(CANCELLED.into());
    }
    let mut best = vec![vec![0f32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            let pair = if scores[i][j] > 0.0 { scores[i][j] + best[i + 1][j + 1] } else { 0.0 };
            best[i][j] = pair.max(best[i + 1][j]).max(best[i][j + 1]);
        }
    }
    let mut row = Vec::new();
    let mut push = |kind, a: Option<usize>, b: Option<usize>| {
        row.push(Row { kind, a: a.map(|i| i as u32), b: b.map(|j| j as u32), changes: vec![], resized: false, shifted: false })
    };
    (0..head).for_each(|i| push(RowKind::Same, Some(i), Some(i)));
    let (mut i, mut j) = (0, 0);
    let mut waiting: Vec<usize> = Vec::new();
    while i < n || j < m {
        if i < n && j < m && scores[i][j] > 0.0 && best[i][j] == scores[i][j] + best[i + 1][j + 1] {
            waiting.drain(..).for_each(|j| push(RowKind::Added, None, Some(head + j)));
            push(RowKind::Same, Some(head + i), Some(head + j));
            (i, j) = (i + 1, j + 1);
        } else if i < n && (j == m || best[i][j] == best[i + 1][j]) {
            push(RowKind::Removed, Some(head + i), None);
            i += 1;
        } else {
            // Listed after the pages removed at the same place.
            waiting.push(j);
            j += 1;
        }
    }
    waiting.drain(..).for_each(|j| push(RowKind::Added, None, Some(head + j)));
    (0..tail).for_each(|k| push(RowKind::Same, Some(a.len() - tail + k), Some(b.len() - tail + k)));
    find_moved(&mut row, a, b);
    Ok(row)
}

/// Turns a removed and an added page with the same content into one moved page.
fn find_moved(rows: &mut Vec<Row>, a: &[Page], b: &[Page]) {
    let alike = |p: &Page, q: &Page| {
        if p.textless() != q.textless() {
            return false;
        }
        if !p.textless() {
            return text_likeness(&p.pairs, &q.pairs) > 0.85;
        }
        let inked = |v: &Vec<u8>| v.iter().map(|&x| x as u32).sum::<u32>() >= 200;
        p.ink.as_ref().zip(q.ink.as_ref()).is_some_and(|(x, y)| inked(x) && ink_likeness(x, y) > 0.93)
    };
    let gone: Vec<usize> = (0..rows.len()).filter(|&r| rows[r].kind == RowKind::Removed).collect();
    let mut used = HashSet::new();
    for r in 0..rows.len() {
        let Some(j) = rows[r].b.filter(|_| rows[r].kind == RowKind::Added) else { continue };
        let from = gone.iter().copied().find(|g| !used.contains(g) && alike(&a[rows[*g].a.unwrap_or(0) as usize], &b[j as usize]));
        if let Some(g) = from {
            used.insert(g);
            rows[r].kind = RowKind::Moved;
            rows[r].a = rows[g].a;
        }
    }
    let mut at = 0;
    rows.retain(|_| {
        at += 1;
        !used.contains(&(at - 1))
    });
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Op {
    Same(usize, usize),
    Gone(usize),
    New(usize),
}

/// The words of two pages, matched up.
#[derive(Default)]
struct TextDiff {
    ops: Vec<Op>,
    /// Words that are not a change although they have no counterpart on the other page.
    flowed_a: HashSet<usize>,
    flowed_b: HashSet<usize>,
}

fn near(a: &Word, b: &Word, by: f32) -> bool {
    a.rects.len() == b.rects.len() && a.rects.iter().zip(&b.rects).all(|(p, q)| (p.x0 - q.x0).abs() < by && (p.y0 - q.y0).abs() < by && (p.x1 - q.x1).abs() < by)
}

impl TextDiff {
    fn new(a: &[Word], b: &[Word]) -> Self {
        let mut d = TextDiff { ops: diff(a, b), ..Default::default() };
        // Files list the text of a page in different orders. What stands at the same place has
        // not changed.
        let (gone, new) = d.open();
        let mut at: HashMap<&str, Vec<usize>> = HashMap::new();
        for j in new {
            at.entry(&b[j].key).or_default().push(j);
        }
        for i in gone {
            let Some(places) = at.get_mut(a[i].key.as_str()) else { continue };
            if let Some(k) = places.iter().position(|&j| near(&a[i], &b[j], 2.0)) {
                d.flowed_a.insert(i);
                d.flowed_b.insert(places.swap_remove(k));
            }
        }
        d
    }

    /// Matches words by where they stand. The words of a turned page are not listed in reading
    /// order.
    fn by_place(a: &[Word], b: &[Word]) -> Self {
        let mut at: HashMap<&str, Vec<usize>> = HashMap::new();
        for (j, w) in b.iter().enumerate() {
            at.entry(&w.key).or_default().push(j);
        }
        let mut second: Vec<Option<usize>> = Vec::with_capacity(a.len());
        for w in a {
            let places = at.get_mut(w.key.as_str());
            second.push(places.and_then(|p| p.iter().position(|&j| near(w, &b[j], 2.0)).map(|k| p.swap_remove(k))));
        }
        // New words are listed after the word before them that both pages have.
        let first: HashMap<usize, usize> = second.iter().enumerate().filter_map(|(i, j)| Some(((*j)?, i))).collect();
        let mut added: HashMap<Option<usize>, Vec<Op>> = HashMap::new();
        let mut after = None;
        for j in 0..b.len() {
            match first.get(&j) {
                Some(&i) => after = Some(i),
                None => added.entry(after).or_default().push(Op::New(j)),
            }
        }
        let mut ops = added.remove(&None).unwrap_or_default();
        for (i, j) in second.iter().enumerate() {
            ops.push(j.map_or(Op::Gone(i), |j| Op::Same(i, j)));
            ops.extend(added.remove(&Some(i)).unwrap_or_default());
        }
        TextDiff { ops, ..Default::default() }
    }

    /// Words that differ, in order.
    fn open(&self) -> (Vec<usize>, Vec<usize>) {
        let gone = self.ops.iter().filter_map(|o| if let Op::Gone(i) = o { Some(*i) } else { None }).filter(|i| !self.flowed_a.contains(i)).collect();
        let new = self.ops.iter().filter_map(|o| if let Op::New(j) = o { Some(*j) } else { None }).filter(|j| !self.flowed_b.contains(j)).collect();
        (gone, new)
    }

    /// Moves the first change one word up, when the word above it is also its last word: it is
    /// then not known which of the two was there before. Says whether that was possible.
    fn slide(&mut self, keys: &[String], first: bool) -> bool {
        let word = |o: &Op| match (o, first) {
            (Op::Gone(i), true) | (Op::Same(i, _), true) => Some(*i),
            (Op::New(j), false) | (Op::Same(_, j), false) => Some(*j),
            _ => None,
        };
        let Some(start) = self.ops.iter().position(|o| !matches!(o, Op::Same(..))) else { return false };
        let end = start + self.ops[start..].iter().take_while(|o| !matches!(o, Op::Same(..))).count();
        let run: Option<Vec<usize>> = self.ops[start..end].iter().map(word).collect();
        let (Some(run), Some(Op::Same(i, j))) = (run, start.checked_sub(1).map(|s| self.ops[s])) else { return false };
        let last = run[run.len() - 1];
        let above = if first { i } else { j };
        if keys[above] != keys[last] {
            return false;
        }
        let at = |k: usize| if first { Op::Gone(above + k) } else { Op::New(above + k) };
        (0..run.len()).for_each(|k| self.ops[start - 1 + k] = at(k));
        self.ops[end - 1] = if first { Op::Same(last, j) } else { Op::Same(i, last) };
        true
    }

    fn shifted(&self, a: &[Word], b: &[Word]) -> bool {
        let (gone, new) = self.open();
        let moved = self.ops.iter().filter(|o| matches!(o, Op::Same(i, j) if !near(&a[*i], &b[*j], 2.0))).count();
        gone.is_empty() && new.is_empty() && (moved > 0 || self.flowed_a.len() != self.flowed_b.len())
    }

    fn changes(&self, p: &Page, q: &Page) -> Vec<Change> {
        let mut out = Vec::new();
        let (mut gone, mut new): (Vec<usize>, Vec<usize>) = (vec![], vec![]);
        let mut close = |gone: &mut Vec<usize>, new: &mut Vec<usize>| {
            if gone.is_empty() && new.is_empty() {
                return;
            }
            let side = |at: &[usize], page: &Page| {
                let mut rects = Vec::new();
                at.iter().flat_map(|&i| &page.words[i].rects).for_each(|r| join(&mut rects, *r, 1.5, false));
                let text: Vec<&str> = at.iter().map(|&i| page.words[i].text.as_str()).collect();
                (text.join(" "), rects.iter().map(|r| to_norm(r, page)).collect::<Vec<_>>())
            };
            let ((before, a), (after, b)) = (side(gone, p), side(new, q));
            out.push(Change { kind: ChangeKind::Text, before, after, a, b });
            gone.clear();
            new.clear();
        };
        for o in &self.ops {
            match o {
                Op::Gone(i) if !self.flowed_a.contains(i) => gone.push(*i),
                Op::New(j) if !self.flowed_b.contains(j) => new.push(*j),
                _ => close(&mut gone, &mut new),
            }
        }
        close(&mut gone, &mut new);
        out
    }
}

/// Longest common subsequence of the words of two pages.
fn diff(a: &[Word], b: &[Word]) -> Vec<Op> {
    let head = a.iter().zip(b).take_while(|(x, y)| x.key == y.key).count();
    let tail = a[head..].iter().rev().zip(b[head..].iter().rev()).take_while(|(x, y)| x.key == y.key).count();
    let (n, m) = (a.len() - head - tail, b.len() - head - tail);
    let mut ops: Vec<Op> = (0..head).map(|i| Op::Same(i, i)).collect();
    // Pages with tens of thousands of words: what is between the ends counts as changed.
    if n * m > 60_000_000 {
        ops.extend((0..n).map(|i| Op::Gone(head + i)).chain((0..m).map(|j| Op::New(head + j))));
    } else {
        let mut len = vec![0u16; (n + 1) * (m + 1)];
        let at = |i: usize, j: usize| i * (m + 1) + j;
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                len[at(i, j)] = if a[head + i].key == b[head + j].key { len[at(i + 1, j + 1)].saturating_add(1) } else { len[at(i + 1, j)].max(len[at(i, j + 1)]) };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < n || j < m {
            if i < n && j < m && a[head + i].key == b[head + j].key {
                ops.push(Op::Same(head + i, head + j));
                (i, j) = (i + 1, j + 1);
            } else if i < n && (j == m || len[at(i + 1, j)] >= len[at(i, j + 1)]) {
                ops.push(Op::Gone(head + i));
                i += 1;
            } else {
                ops.push(Op::New(head + j));
                j += 1;
            }
        }
    }
    ops.extend((0..tail).map(|k| Op::Same(a.len() - tail + k, b.len() - tail + k)));
    join_scraps(&ops)
}

/// A rewritten sentence still shares an "and" or "the" with the old one. Such scraps between
/// larger changes are made part of the change.
fn join_scraps(ops: &[Op]) -> Vec<Op> {
    let mut runs: Vec<(bool, Vec<Op>)> = Vec::new();
    for &o in ops {
        let same = matches!(o, Op::Same(..));
        match runs.last_mut().filter(|r| r.0 == same) {
            Some(r) => r.1.push(o),
            None => runs.push((same, vec![o])),
        }
    }
    let sizes: Vec<usize> = runs.iter().map(|r| r.1.len()).collect();
    let mut out = Vec::with_capacity(ops.len());
    for (k, (same, run)) in runs.into_iter().enumerate() {
        let scrap = same && k > 0 && k + 1 < sizes.len() && run.len() <= 3 && run.len() * 4 <= sizes[k - 1].min(sizes[k + 1]);
        for o in run {
            match o {
                Op::Same(i, j) if scrap => out.extend([Op::Gone(i), Op::New(j)]),
                o => out.push(o),
            }
        }
    }
    out
}

/// A paragraph added to one page pushes the last lines to the next page, and so on to the end
/// of the document. Words that left one page and stand on the next are no change.
fn forget_flow(rows: &[Row], texts: &mut [Option<TextDiff>], a: &[Page], b: &[Page]) {
    let page = |i: Option<u32>, pages: &'_ [Page]| i.map_or(vec![], |i| pages[i as usize].words.iter().map(|w| w.key.clone()).collect::<Vec<_>>());
    let keys: Vec<(Vec<String>, Vec<String>)> = rows.iter().map(|r| (page(r.a, a), page(r.b, b))).collect();
    for r in 1..rows.len() {
        let (before, after) = texts.split_at_mut(r);
        let (one, next) = (&mut before[r - 1], &mut after[0]);
        // Pushed on: gone from the end of the page, new at the start of the next. Or pulled
        // back: new at the end, gone from the start of the next.
        for pushed in [true, false] {
            let (from, to) = if pushed { (&keys[r - 1].0, &keys[r].1) } else { (&keys[r - 1].1, &keys[r].0) };
            let tail = open(one, from.len(), pushed);
            let undo = next.as_ref().map(|t| t.ops.clone());
            let found = loop {
                let head = open(next, to.len(), !pushed);
                if let Some(t) = overlap(&tail, from, &head, to) {
                    break Some((t, head));
                }
                if !next.as_mut().is_some_and(|t| t.slide(to, !pushed)) {
                    break None;
                }
            };
            match found {
                Some((t, head)) => {
                    forgive(one, &tail[tail.len() - t..], pushed);
                    forgive(next, &head[..t], !pushed);
                }
                None => next.iter_mut().zip(undo).for_each(|(t, ops)| t.ops = ops),
            }
        }
    }
}

/// The changed words of the first or the second page of a pair; all, when it stands alone.
fn open(t: &Option<TextDiff>, words: usize, first: bool) -> Vec<usize> {
    match t {
        Some(t) => if first { t.open().0 } else { t.open().1 },
        None => (0..words).collect(),
    }
}

fn forgive(t: &mut Option<TextDiff>, words: &[usize], first: bool) {
    if let Some(t) = t {
        if first { t.flowed_a.extend(words) } else { t.flowed_b.extend(words) }
    }
}

/// How many words at the end of one list are the start of the other.
fn overlap(tail: &[usize], from: &[String], head: &[usize], to: &[String]) -> Option<usize> {
    const LEAST: usize = 3;
    (LEAST..=tail.len().min(head.len())).rev().find(|&t| tail[tail.len() - t..].iter().zip(&head[..t]).all(|(&i, &j)| from[i] == to[j]))
}

/// Resolution of the visual comparison.
const DPI: f32 = 100.0;
const CELL: usize = 6;

struct Picture {
    img: RgbImage,
    /// Added to every channel value, so that both papers are white.
    paper: [u8; 3],
}

impl Picture {
    fn render(doc: &PdfDocument, index: u32, page: &Page, scale: f32, textless: bool) -> Result<Self, String> {
        let (w, h) = ((page.w * scale).round().max(8.0) as Pixels, (page.h * scale).round().max(8.0) as Pixels);
        // The size is meant before the turn.
        let (w, h) = if page.turn % 180 == 0 { (w, h) } else { (h, w) };
        let mut cfg = PdfRenderConfig::new().set_target_size(w, h).render_form_data(true).render_annotations(true);
        if page.turn != 0 {
            cfg = cfg.rotate(renderer::render_rotation(page.turn), true);
        }
        let shown = doc.pages().get(index as PdfPageIndex).map_err(|e| e.to_string())?;
        let img = shown.render_with_config(&cfg).and_then(|b| b.as_image()).map_err(|e| e.to_string())?.to_rgb8();
        let mut paper = [0; 3];
        if textless {
            for (c, add) in paper.iter_mut().enumerate() {
                let channel: Vec<u8> = img.pixels().step_by(7).map(|p| p[c]).collect();
                *add = (255 - percentile(&channel, 0.8)).min(60);
            }
        }
        Ok(Picture { img, paper })
    }

    fn at(&self, x: i32, y: i32) -> [i32; 3] {
        if x < 0 || y < 0 || x >= self.img.width() as i32 || y >= self.img.height() as i32 {
            return [255; 3];
        }
        let p = self.img.get_pixel(x as u32, y as u32);
        [0, 1, 2].map(|c| (p[c] as i32 + self.paper[c] as i32).min(255))
    }

    /// A scan can be paler as a whole: this one gets the contrast of the other. `ink` tells what
    /// is printed there.
    fn match_contrast(&mut self, other: &Picture, ink: &Ink) {
        let depth = |p: &Picture| {
            let dark = p.img.enumerate_pixels().step_by(3).filter(|(x, y, _)| ink.is_dark(*x, *y)).map(|(_, _, v)| 255 - (v[1] as i32 + p.paper[1] as i32).min(255));
            let (sum, n) = dark.fold((0i64, 1i64), |(s, n), v| (s + v as i64, n + 1));
            sum as f32 / n as f32
        };
        let by = (depth(other).max(1.0) / depth(self).max(1.0)).clamp(0.5, 2.0);
        let paper = self.paper;
        for v in self.img.pixels_mut() {
            for c in 0..3 {
                let dark = 255 - (v[c] as i32 + paper[c] as i32).min(255);
                // Grey paper and shadows are not print and stay as they are.
                let print = ((dark as f32 - 40.0) / 40.0).clamp(0.0, 1.0);
                v[c] = (255.0 - dark as f32 * (1.0 + (by - 1.0) * print)).clamp(0.0, 255.0) as u8;
            }
        }
        self.paper = [0; 3];
    }

    /// Whether `v` is found within `reach` pixels of a place, allowing for soft edges.
    fn has(&self, v: [i32; 3], x: i32, y: i32, reach: i32, tolerance: i32) -> bool {
        let (mut lo, mut hi) = ([255; 3], [0; 3]);
        for dy in -reach..=reach {
            for dx in -reach..=reach {
                let p = self.at(x + dx, y + dy);
                for c in 0..3 {
                    lo[c] = lo[c].min(p[c]);
                    hi[c] = hi[c].max(p[c]);
                }
            }
        }
        (0..3).all(|c| v[c] >= lo[c] - tolerance && v[c] <= hi[c] + tolerance)
    }
}

/// Where the pages look different apart from their words.
fn visual_changes(da: &PdfDocument, db: &PdfDocument, (i, j): (u32, u32), (p, q): (&Page, &Page), text: &TextDiff) -> Result<Vec<Change>, String> {
    let scale = (DPI / 72.0).min(1600.0 / p.w.max(p.h).max(q.w).max(q.h));
    if p.words.is_empty() || q.words.is_empty() {
        return scan_changes((da, db), (i, j), (p, q), scale);
    }
    let (a, b) = (Picture::render(da, i, p, scale, false)?, Picture::render(db, j, q, scale, false)?);
    const TOLERANCE: i32 = 48;
    let (w, h) = (a.img.width().max(b.img.width()) as usize, a.img.height().max(b.img.height()) as usize);

    // Words are compared as text. Only those that stand where they were are looked at as well,
    // which finds other colours and fonts.
    let mut ignored = vec![false; w * h];
    let mut ignore = |r: &Rect| {
        let edge = |v: f32, by: i32| (v * scale) as i32 + by;
        for y in edge(r.y0, -2).max(0)..edge(r.y1, 3).min(h as i32) {
            for x in edge(r.x0, -2).max(0)..edge(r.x1, 3).min(w as i32) {
                ignored[y as usize * w + x as usize] = true;
            }
        }
    };
    let mut moves: HashMap<(i32, i32), usize> = HashMap::new();
    for o in &text.ops {
        let (first, second) = match o {
            Op::Same(i, j) => (Some(&p.words[*i]), Some(&q.words[*j])),
            Op::Gone(i) => (Some(&p.words[*i]), None),
            Op::New(j) => (None, Some(&q.words[*j])),
        };
        if let (Some(f), Some(s)) = (first, second) {
            if near(f, s, 0.6) {
                continue;
            }
            let by = |f: f32, s: f32| ((s - f) * scale).round() as i32;
            *moves.entry((by(f.rects[0].x0, s.rects[0].x0), by(f.rects[0].y0, s.rects[0].y0))).or_default() += 1;
        }
        first.into_iter().chain(second).flat_map(|w| &w.rects).for_each(&mut ignore);
    }
    // Pictures and lines that moved along with the text have not changed either.
    let mut moves: Vec<_> = moves.into_iter().filter(|m| m.1 >= 3).collect();
    moves.sort_by_key(|m| (std::cmp::Reverse(m.1), m.0));
    moves.truncate(3);
    let moved_along = |x: i32, y: i32| {
        let whole = |m: &(i32, i32)| b.has(a.at(x, y), x + m.0, y + m.1, 1, TOLERANCE);
        let from = |m: &(i32, i32)| a.has(b.at(x, y), x - m.0, y - m.1, 1, TOLERANCE);
        moves.iter().any(|(m, _)| whole(m)) && moves.iter().any(|(m, _)| from(m))
    };

    let (cw, ch) = (w.div_ceil(CELL), h.div_ceil(CELL));
    let mut cells = vec![0u32; cw * ch];
    for y in 0..h {
        for x in 0..w {
            if !ignored[y * w + x] && differs(&a, &b, x as i32, y as i32, 1, TOLERANCE) && !moved_along(x as i32, y as i32) {
                cells[y / CELL * cw + x / CELL] += 1;
            }
        }
    }
    let place = |r: &Rect, page: &Page| to_norm(&in_points(r, CELL as f32 / scale, page), page);
    Ok(regions(&cells, cw, ch, 5).iter().map(|r| visual(place(r, p), place(r, q))).collect())
}

fn visual(a: NormRect, b: NormRect) -> Change {
    Change { kind: ChangeKind::Visual, before: String::new(), after: String::new(), a: vec![a], b: vec![b] }
}

/// An area in other units, as far as it lies on the page.
fn in_points(r: &Rect, unit: f32, page: &Page) -> Rect {
    let (x, y) = (|v: f32| (v * unit).clamp(0.0, page.w), |v: f32| (v * unit).clamp(0.0, page.h));
    Rect::new(x(r.x0), y(r.y0), x(r.x1), y(r.y1))
}

/// Whether either picture has something at a place that the other has not even nearby.
fn differs(a: &Picture, b: &Picture, x: i32, y: i32, reach: i32, tolerance: i32) -> bool {
    let (v, u) = (a.at(x, y), b.at(x, y));
    (0..3).any(|c| (v[c] - u[c]).abs() > tolerance) && !(b.has(v, x, y, reach, tolerance) && a.has(u, x, y, reach, tolerance))
}

/// Where the pages look different when one of them, or both, are only a picture. The second is
/// laid over the first, then colours and areas are compared, and at twice the size strokes.
fn scan_changes((da, db): (&PdfDocument, &PdfDocument), (i, j): (u32, u32), (p, q): (&Page, &Page), scale: f32) -> Result<Vec<Change>, String> {
    const FINE: usize = 2;
    /// Scanners leave shadows along the edges of the paper, about 2 mm wide.
    const EDGE: usize = 8;
    let fine = scale * FINE as f32;
    let (a, b) = (Picture::render(da, i, p, fine, true)?, Picture::render(db, j, q, fine, true)?);
    if a.img == b.img {
        return Ok(Vec::new());
    }
    let ink = Ink::new(&a.img);
    let placement = Placement::find(&ink, &Ink::new(&b.img));
    let (w, h) = a.img.dimensions();
    let mut b = Picture { img: placement.draw(&b.img, w, h, b.paper.map(|add| 255 - add)), paper: b.paper };
    let strokes = strokes(&ink, &Ink::new(&b.img), EDGE * FINE);

    let half = |p: Picture| Picture { img: image::imageops::thumbnail(&p.img, w.div_ceil(FINE as u32), h.div_ceil(FINE as u32)), paper: p.paper };
    b.match_contrast(&a, &ink);
    let (a, b) = (half(a), half(b));
    let (w, h) = (a.img.width() as usize, a.img.height() as usize);
    let inside = |x: usize, y: usize| (EDGE..w.saturating_sub(EDGE)).contains(&x) && (EDGE..h.saturating_sub(EDGE)).contains(&y);
    let (cw, ch) = (w.div_ceil(CELL), h.div_ceil(CELL));
    let mut cells = vec![0u32; cw * ch];
    for (x, y) in (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).filter(|&(x, y)| inside(x, y)) {
        cells[y / CELL * cw + x / CELL] += differs(&a, &b, x as i32, y as i32, 2, 72) as u32;
    }
    const LEAST: u32 = 24;
    for (x, y) in strokes.into_iter().map(|(x, y)| (x / FINE, y / FINE)) {
        cells[y / CELL * cw + x / CELL] += LEAST;
    }
    let found = regions(&cells, cw, ch, LEAST);
    Ok(found
        .iter()
        .map(|r| {
            // With some room, as often only a part of a letter differs.
            let unit = (CELL * FINE) as f32;
            let r = Rect::new((r.x0 - 0.5) * unit, (r.y0 - 0.5) * unit, (r.x1 + 0.5) * unit, (r.y1 + 0.5) * unit);
            let place = |r: &Rect, page: &Page| to_norm(&in_points(r, 1.0 / fine, page), page);
            visual(place(&r, p), place(&placement.area(&r), q))
        })
        .collect())
}

/// Groups marked cells that lie close together. More than a page can show become one.
fn regions(cells: &[u32], w: usize, h: usize, least: u32) -> Vec<Rect> {
    const MOST: usize = 40;
    const GAP: i32 = 2;
    let mut seen = vec![false; cells.len()];
    let mut out: Vec<Rect> = Vec::new();
    for start in 0..cells.len() {
        if cells[start] < 2 || seen[start] {
            continue;
        }
        seen[start] = true;
        let (mut stack, mut count) = (vec![start], 0);
        let mut r: Option<Rect> = None;
        while let Some(c) = stack.pop() {
            count += cells[c];
            let (x, y) = ((c % w) as i32, (c / w) as i32);
            let cell = Rect::new(x as f32, y as f32, x as f32 + 1.0, y as f32 + 1.0);
            r = Some(r.map_or(cell, |r| r.union(&cell)));
            for v in (y - GAP).max(0)..=(y + GAP).min(h as i32 - 1) {
                for u in (x - GAP).max(0)..=(x + GAP).min(w as i32 - 1) {
                    let n = v as usize * w + u as usize;
                    if cells[n] >= 2 && !seen[n] {
                        seen[n] = true;
                        stack.push(n);
                    }
                }
            }
        }
        out.extend(r.filter(|_| count >= least));
    }
    // Boxes inside or across each other say the same thing twice.
    let mut merged: Vec<Rect> = Vec::new();
    for mut r in out {
        while let Some(k) = merged.iter().position(|m| m.intersects(&r)) {
            r = r.union(&merged.swap_remove(k));
        }
        merged.push(r);
    }
    if merged.len() > MOST {
        merged = merged.into_iter().reduce(|a, b| a.union(&b)).into_iter().collect();
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::content;
    use crate::pdf::testutil::{image_pdf, lines_pdf};
    use lopdf::Document;

    /// Eight lines of prose that no other `seed` shares.
    fn prose(seed: usize) -> Vec<String> {
        const WORDS: [&str; 12] = ["river", "copper", "market", "window", "garden", "letter", "engine", "winter", "harbour", "ladder", "silver", "meadow"];
        (0..8).map(|l| (0..9).map(|w| format!("{}{}", WORDS[(seed * 5 + l * 7 + w * w) % 12], (seed * 31 + l * 9 + w) % 97)).collect::<Vec<_>>().join(" ")).collect()
    }

    fn side(doc: &Document) -> (Vec<u8>, Vec<(Rect, i32)>) {
        let mut bytes = Vec::new();
        doc.clone().save_to(&mut bytes).unwrap();
        (bytes, doc.get_pages().values().map(|&p| (content::page_box(doc, p), content::page_rotation(doc, p))).collect())
    }

    fn run(a: &Document, b: &Document) -> Option<Report> {
        if !renderer::init(None) {
            eprintln!("pdfium not available; skipping");
            return None;
        }
        let (a, b) = (side(a), side(b));
        let of = |s: &(Vec<u8>, Vec<(Rect, i32)>)| -> Side<'static> { Side { bytes: Box::leak(s.0.clone().into_boxed_slice()), password: None, pages: s.1.clone() } };
        Some(compare(&of(&a), &of(&b), &|_, _, _| {}, &AtomicBool::new(false)).unwrap())
    }

    fn kinds(r: &Report) -> Vec<(RowKind, Option<u32>, Option<u32>)> {
        r.rows.iter().map(|r| (r.kind, r.a, r.b)).collect()
    }

    #[test]
    fn an_inserted_page_is_one_difference() {
        let a: Vec<_> = (0..6).map(prose).collect();
        let mut b = a.clone();
        b.insert(2, prose(40));
        b.remove(5);
        let Some(r) = run(&lines_pdf(&a), &lines_pdf(&b)) else { return };
        use RowKind::*;
        assert_eq!(
            kinds(&r),
            [(Same, Some(0), Some(0)), (Same, Some(1), Some(1)), (Added, None, Some(2)), (Same, Some(2), Some(3)), (Same, Some(3), Some(4)), (Removed, Some(4), None), (Same, Some(5), Some(5))]
        );
        assert!(!r.same_file && r.rows.iter().all(|r| r.changes.is_empty()));
    }

    #[test]
    fn a_page_elsewhere_in_the_order_has_moved() {
        let a: Vec<_> = (0..5).map(prose).collect();
        let mut b = a.clone();
        let p = b.remove(4);
        b.insert(1, p);
        let Some(r) = run(&lines_pdf(&a), &lines_pdf(&b)) else { return };
        assert_eq!(kinds(&r)[1], (RowKind::Moved, Some(4), Some(1)));
        assert_eq!(r.rows.len(), 5);
        assert_eq!(r.rows.iter().filter(|r| r.kind == RowKind::Same).count(), 4);
    }

    #[test]
    fn changed_words_are_marked_where_they_stand() {
        let mut a = vec![prose(1), prose(2)];
        a[1][3] = "Payment is due within 30 days of delivery".into();
        let mut b = a.clone();
        b[1][3] = "Payment is due within 14 days of delivery".into();
        let Some(r) = run(&lines_pdf(&a), &lines_pdf(&b)) else { return };
        assert_eq!((r.rows[0].kind, r.rows[1].kind), (RowKind::Same, RowKind::Changed));
        let c = &r.rows[1].changes;
        assert_eq!(c.len(), 1, "{c:?}");
        assert_eq!((c[0].kind, c[0].before.as_str(), c[0].after.as_str()), (ChangeKind::Text, "30", "14"));
        assert_eq!((c[0].a.len(), c[0].b.len()), (1, 1));
        let y = (72.0 + 3.0 * 16.0) / 792.0;
        assert!((c[0].a[0].y - y).abs() < 0.02 && c[0].a[0].h < 0.03 && c[0].a[0].x > 0.25, "{:?}", c[0].a[0]);
    }

    #[test]
    fn text_that_flows_to_the_next_page_is_no_change() {
        let lines: Vec<String> = (0..12).flat_map(prose).collect();
        let mut longer = lines.clone();
        longer.insert(10, "One entirely new sentence stands here".into());
        let pages = |l: &[String]| l.chunks(32).map(<[String]>::to_vec).collect::<Vec<_>>();
        let Some(r) = run(&lines_pdf(&pages(&lines)), &lines_pdf(&pages(&longer))) else { return };
        let changes: Vec<_> = r.rows.iter().filter(|r| r.kind != RowKind::Added).flat_map(|r| &r.changes).collect();
        assert_eq!(changes.len(), 1, "{changes:?}");
        assert_eq!((changes[0].before.as_str(), changes[0].after.as_str()), ("", "One entirely new sentence stands here"));
        assert!(r.rows[1].shifted);
    }

    #[test]
    fn scans_are_compared_by_their_looks() {
        let mut a = image_pdf(200, 200, 300.0);
        let mut b = image_pdf(200, 200, 300.0);
        for (doc, extra) in [(&mut a, ""), (&mut b, "1 0 0 rg 400 150 60 30 re f")] {
            let page = *doc.get_pages().get(&1).unwrap();
            content::set_page_content(doc, page, format!("q 300 0 0 300 72 400 cm /Im1 Do Q {extra}").into_bytes()).unwrap();
        }
        let Some(r) = run(&a, &a.clone()) else { return };
        assert!(r.same_file && r.rows[0].kind == RowKind::Same);
        let r = run(&a, &b).unwrap();
        assert_eq!(r.rows[0].changes.len(), 1, "{:?}", r.rows[0]);
        let c = &r.rows[0].changes[0];
        assert_eq!(c.kind, ChangeKind::Visual);
        let (x, y) = (c.a[0].x * 612.0, c.a[0].y * 792.0);
        assert!((x - 400.0).abs() < 8.0 && (y - (792.0 - 180.0)).abs() < 8.0, "{c:?}");
    }

    #[test]
    fn a_new_colour_is_a_visual_change() {
        let mut a = lines_pdf(&[prose(3)]);
        let mut b = a.clone();
        let page = *b.get_pages().get(&1).unwrap();
        let mut ops = b.get_page_content(page);
        ops.splice(0..0, b"1 0 0 rg ".iter().copied());
        content::set_page_content(&mut b, page, ops).unwrap();
        let Some(r) = run(&a, &b) else { return };
        assert_eq!(r.rows[0].kind, RowKind::Changed);
        assert!(!r.rows[0].changes.is_empty() && r.rows[0].changes.iter().all(|c| c.kind == ChangeKind::Visual));
        // Saved again without a change: no difference, though the bytes are others.
        a.renumber_objects_with(500);
        let mut other = a.clone();
        other.add_object(1);
        assert_eq!(kinds(&run(&a, &other).unwrap()), [(RowKind::Same, Some(0), Some(0))]);
    }

    #[test]
    fn a_turned_page_is_compared_upright() {
        let a = lines_pdf(&[prose(1), prose(2)]);
        let mut b = a.clone();
        let page = *b.get_pages().get(&1).unwrap();
        b.get_dictionary_mut(page).unwrap().set("Rotate", 90);
        content::wrap_and_append(&mut b, page, b"1 0 0 rg 400 150 60 30 re f".to_vec()).unwrap();
        let Some(r) = run(&a, &b) else { return };
        assert_eq!((r.rows[0].kind, r.rows[0].resized, r.rows[1].kind), (RowKind::Changed, true, RowKind::Same));
        assert_eq!(r.rows[0].changes.len(), 1, "{:?}", r.rows[0].changes);
        let (p, q) = (r.rows[0].changes[0].a[0], r.rows[0].changes[0].b[0]);
        assert!((p.x * 612.0 - 400.0).abs() < 8.0 && (p.y * 792.0 - 612.0).abs() < 8.0, "{p:?}");
        assert!((q.x * 792.0 - 150.0).abs() < 8.0 && (q.y * 612.0 - 400.0).abs() < 8.0, "{q:?}");
    }

    #[test]
    fn stops_when_told_to() {
        if !renderer::init(None) {
            return;
        }
        let (a, b) = (side(&lines_pdf(&[prose(1)])), side(&lines_pdf(&[prose(2)])));
        let of = |s: &'static (Vec<u8>, Vec<(Rect, i32)>)| Side { bytes: &s.0, password: None, pages: s.1.clone() };
        let e = compare(&of(Box::leak(Box::new(a))), &of(Box::leak(Box::new(b))), &|_, _, _| {}, &AtomicBool::new(true)).unwrap_err();
        assert!(is_cancelled(&e));
    }

    #[test]
    fn hyphens_and_ligatures_do_not_split_words() {
        let r = |x: f32| Some(Rect::new(x, 0.0, x + 5.0, 10.0));
        let chars: Vec<(char, Option<Rect>)> = "of\u{fb01}ce exam\u{2}\r\nple".chars().enumerate().map(|(i, c)| (c, if c.is_whitespace() { None } else { r(i as f32 * 5.0) })).collect();
        let w = words(&chars);
        assert_eq!(w.iter().map(|w| w.key.as_str()).collect::<Vec<_>>(), ["office", "example"]);
    }

    /// A scan of the lines: a grey, noisy picture, turned and shifted.
    fn scan(lines: &[String], degrees: f32, shift: f32, seed: u32) -> Document {
        let mut bytes = Vec::new();
        lines_pdf(&[lines.to_vec()]).save_to(&mut bytes).unwrap();
        let page = renderer::render_page(&bytes, None, 0, 1700, 0).unwrap().to_luma8();
        let (sin, cos) = degrees.to_radians().sin_cos();
        let (cx, cy) = (page.width() as f32 / 2.0, page.height() as f32 / 2.0);
        let mut noise = seed;
        let img = image::GrayImage::from_fn(page.width(), page.height(), |x, y| {
            let (u, v) = (x as f32 - cx - shift, y as f32 - cy + shift);
            let (u, v) = (cos * u + sin * v + cx, cos * v - sin * u + cy);
            let at = |dx: u32, dy: u32| page.get_pixel_checked(u.max(0.0) as u32 + dx, v.max(0.0) as u32 + dy).map_or(255.0, |p| p[0] as f32);
            let (fx, fy) = (u.max(0.0).fract(), v.max(0.0).fract());
            let ink = (at(0, 0) * (1.0 - fx) + at(1, 0) * fx) * (1.0 - fy) + (at(0, 1) * (1.0 - fx) + at(1, 1) * fx) * fy;
            noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            image::Luma([(ink * 0.85 + 20.0 + (noise >> 27) as f32) as u8])
        });
        let png = crate::pdf::picture::write_png(&image::DynamicImage::ImageLuma8(img), 200).unwrap();
        crate::pdf::picture::to_pdf(&png, crate::pdf::picture::PictureLayout { page: crate::pdf::picture::PageSize::Letter, margin_mm: 0.0 }).unwrap()
    }

    #[test]
    fn one_changed_digit_is_found_in_a_tilted_scan() {
        if !renderer::init(None) {
            eprintln!("pdfium not available; skipping");
            return;
        }
        let mut lines = [prose(1), prose(2)].concat();
        lines[7] = "the rent of 900 euros is due on the first day".into();
        let before = scan(&lines, 0.2, 0.0, 1);
        let again = run(&before, &scan(&lines, -0.9, 9.0, 2)).unwrap();
        assert_eq!(kinds(&again), [(RowKind::Same, Some(0), Some(0))], "noise and tilt are no change: {:?}", again.rows[0].changes);
        lines[7] = lines[7].replace("900", "950");
        let r = run(&before, &scan(&lines, -0.9, 9.0, 3)).unwrap();
        let changes = &r.rows[0].changes;
        assert_eq!(changes.len(), 1, "{changes:?}");
        // On the eighth line, behind "the rent of 9".
        let (x, y) = ((changes[0].a[0].x + changes[0].a[0].w / 2.0) * 612.0, (changes[0].a[0].y + changes[0].a[0].h / 2.0) * 792.0);
        assert!((130.0..150.0).contains(&x) && (180.0..204.0).contains(&y), "{x} {y}");
    }
}
