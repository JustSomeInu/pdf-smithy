//! Finding text to redact: a typed word or phrase, e-mail addresses, IBANs and card numbers.
//!
//! Matching runs on the characters pdfium extracts from a page (plus OCR words the user has
//! already recognized), so a match can span line breaks, hyphenation and separately
//! positioned glyphs. Each match becomes one box per line, large enough for the redactor to
//! remove every glyph in it. `leftover_text` is the opposite check: it reads a finished
//! document back and reports text that still sits under a redaction box.

use std::ops::Range;

use pdfium_render::prelude::*;
use serde::{Deserialize, Serialize};

use super::geom::{user_rect_to_norm, NormRect, Rect};
use super::ocr::OcrWord;
use super::renderer;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SearchKind {
    #[default]
    Text,
    Email,
    Iban,
    Card,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Query {
    #[serde(default)]
    pub kind: SearchKind,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub match_case: bool,
    #[serde(default)]
    pub whole_word: bool,
}

/// One occurrence, with its boxes in the source page's displayed frame.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Match {
    pub before: String,
    pub text: String,
    pub after: String,
    pub rects: Vec<NormRect>,
}

#[derive(Debug, Default)]
pub struct PageMatches {
    pub matches: Vec<Match>,
    /// False when the page has no text layer (or one that does not map to characters) and no
    /// OCR result, so nothing on it could be searched.
    pub searchable: bool,
}

/// Page text reduced to a comparable form: one character per kept source character.
pub(super) struct Folded {
    pub(super) chars: Vec<char>,
    /// Index of the source character behind each folded one.
    pub(super) source: Vec<usize>,
}

pub(super) fn fold(raw: &[char]) -> Folded {
    let mut out = Folded { chars: Vec::with_capacity(raw.len()), source: Vec::with_capacity(raw.len()) };
    let mut push = |c: char, i: usize| {
        out.chars.push(c);
        out.source.push(i);
    };
    let mut i = 0;
    while i < raw.len() {
        let c = raw[i];
        if c.is_whitespace() {
            let start = i;
            while i < raw.len() && raw[i].is_whitespace() {
                i += 1;
            }
            push(' ', start);
            continue;
        }
        match c {
            // Soft hyphens (pdfium reports a line-end hyphen as U+0002): the word goes on
            // after the line break.
            '\u{2}' | '\u{ad}' | '\u{fffe}' => {
                let end = i + 1 + raw[i + 1..].iter().take_while(|c| c.is_whitespace()).count();
                if raw[i + 1..end].iter().any(|c| matches!(c, '\r' | '\n')) {
                    i = end;
                    continue;
                }
            }
            '\u{200b}'..='\u{200d}' | '\u{feff}' => {}
            '\u{2018}' | '\u{2019}' => push('\'', i),
            '\u{201c}' | '\u{201d}' => push('"', i),
            '\u{2010}'..='\u{2014}' => push('-', i),
            '\u{fb00}' => "ff".chars().for_each(|c| push(c, i)),
            '\u{fb01}' => "fi".chars().for_each(|c| push(c, i)),
            '\u{fb02}' => "fl".chars().for_each(|c| push(c, i)),
            '\u{fb03}' => "ffi".chars().for_each(|c| push(c, i)),
            '\u{fb04}' => "ffl".chars().for_each(|c| push(c, i)),
            _ => push(c, i),
        }
        i += 1;
    }
    out
}

fn lower(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

fn boundary(chars: &[char], r: &Range<usize>) -> bool {
    let word = |i: usize| chars.get(i).is_some_and(|c| c.is_alphanumeric());
    !(r.start > 0 && word(r.start - 1)) && !word(r.end)
}

fn find_text(chars: &[char], q: &Query) -> Vec<Range<usize>> {
    let typed: Vec<char> = q.text.trim().chars().collect();
    let same = |a: char, b: char| if q.match_case { a == b } else { lower(a) == lower(b) };
    let needle = fold(&typed).chars;
    let mut out = Vec::new();
    let mut i = 0;
    while !needle.is_empty() && i + needle.len() <= chars.len() {
        let r = i..i + needle.len();
        if chars[r.clone()].iter().zip(&needle).all(|(&a, &b)| same(a, b)) && (!q.whole_word || boundary(chars, &r)) {
            i = r.end;
            out.push(r);
        } else if let Some(end) = spaced_match(chars, i, &needle, &same) {
            out.push(i..end);
            i = end;
        } else {
            i += 1;
        }
    }
    out
}

/// Letter-spaced text (`J a n e`) is extracted with a space after every character. Returns
/// the end of `needle` written that way at `start`.
fn spaced_match(chars: &[char], start: usize, needle: &[char], same: &dyn Fn(char, char) -> bool) -> Option<usize> {
    let letters: Vec<char> = needle.iter().copied().filter(|&c| c != ' ').collect();
    let end = start + 2 * letters.len().checked_sub(1).filter(|&n| n >= 2)? + 1;
    let window = chars.get(start..end)?;
    let ok = window.iter().enumerate().all(|(k, &c)| if k % 2 == 0 { same(c, letters[k / 2]) } else { c == ' ' });
    ok.then_some(end)
}

fn find_emails(chars: &[char]) -> Vec<Range<usize>> {
    let local = |c: char| c.is_alphanumeric() || "._%+-'".contains(c);
    let domain = |c: char| c.is_alphanumeric() || ".-".contains(c);
    let mut out: Vec<Range<usize>> = Vec::new();
    for at in (0..chars.len()).filter(|&i| chars[i] == '@') {
        let floor = out.last().map_or(0, |r| r.end);
        let mut start = at;
        while start > floor && local(chars[start - 1]) {
            start -= 1;
        }
        while start < at && matches!(chars[start], '.' | '\'' | '-') {
            start += 1;
        }
        let mut end = at + 1;
        while end < chars.len() && domain(chars[end]) {
            end += 1;
        }
        while end > at + 1 && !chars[end - 1].is_alphanumeric() {
            end -= 1;
        }
        let host: String = chars[at + 1..end].iter().collect();
        let tld_ok = host.rsplit_once('.').is_some_and(|(name, tld)| !name.is_empty() && tld.chars().count() >= 2 && !tld.chars().any(|c| c.is_numeric()));
        if start < at && tld_ok {
            out.push(start..end);
        }
    }
    out
}

/// Characters from `start` accepted by `keep`, allowing one separator between them.
fn compact(chars: &[char], start: usize, max: usize, keep: impl Fn(char) -> bool, separators: &str) -> Vec<(char, usize)> {
    let mut out = Vec::new();
    let mut i = start;
    while i < chars.len() && out.len() < max {
        if keep(chars[i]) {
            out.push((chars[i], i));
            i += 1;
        } else if !out.is_empty() && separators.contains(chars[i]) && chars.get(i + 1).is_some_and(|&c| keep(c)) {
            i += 1;
        } else {
            break;
        }
    }
    out
}

fn iban_length(country: [char; 2]) -> Option<usize> {
    Some(match country {
        ['N', 'O'] => 15,
        ['B', 'E'] => 16,
        ['D', 'K'] | ['F', 'I'] | ['N', 'L'] => 18,
        ['S', 'I'] => 19,
        ['A', 'T'] | ['E', 'E'] | ['L', 'T'] | ['L', 'U'] => 20,
        ['C', 'H'] | ['H', 'R'] | ['L', 'I'] | ['L', 'V'] => 21,
        ['B', 'G'] | ['D', 'E'] | ['G', 'B'] | ['I', 'E'] => 22,
        ['C', 'Z'] | ['E', 'S'] | ['R', 'O'] | ['S', 'E'] | ['S', 'K'] => 24,
        ['P', 'T'] => 25,
        ['I', 'S'] | ['T', 'R'] => 26,
        ['F', 'R'] | ['G', 'R'] | ['I', 'T'] | ['M', 'C'] | ['S', 'M'] => 27,
        ['C', 'Y'] | ['H', 'U'] | ['P', 'L'] => 28,
        ['M', 'T'] => 31,
        _ => return None,
    })
}

fn iban_valid(s: &[(char, usize)]) -> bool {
    let rem = s[4..].iter().chain(&s[..4]).fold(0u32, |r, (c, _)| {
        let v = c.to_digit(36).unwrap_or(0);
        (r * if v > 9 { 100 } else { 10 } + v) % 97
    });
    rem == 1
}

fn luhn_valid(s: &[(char, usize)]) -> bool {
    let sum: u32 = s
        .iter()
        .rev()
        .enumerate()
        .map(|(i, (c, _))| {
            let d = c.to_digit(10).unwrap_or(0);
            if i % 2 == 0 { d } else if d > 4 { d * 2 - 9 } else { d * 2 }
        })
        .sum();
    sum % 10 == 0
}

/// Scans for candidates starting on a word boundary; `parse` returns the end of a match.
fn scan(chars: &[char], parse: impl Fn(usize) -> Option<usize>) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let end = if i == 0 || !chars[i - 1].is_alphanumeric() { parse(i) } else { None };
        match end {
            Some(end) => {
                out.push(i..end);
                i = end;
            }
            None => i += 1,
        }
    }
    out
}

fn find_ibans(chars: &[char]) -> Vec<Range<usize>> {
    scan(chars, |i| {
        let s = compact(chars, i, 34, |c| c.is_ascii_alphanumeric(), " ");
        let shape = s.len() >= 15 && s[..2].iter().all(|(c, _)| c.is_ascii_alphabetic()) && s[2..4].iter().all(|(c, _)| c.is_ascii_digit());
        if !shape {
            return None;
        }
        let country = [s[0].0.to_ascii_uppercase(), s[1].0.to_ascii_uppercase()];
        let ends_word = |n: usize| boundary(chars, &(i..s[n - 1].1 + 1));
        let ok = |n: &usize| *n <= s.len() && ends_word(*n) && iban_valid(&s[..*n]);
        let n = match iban_length(country) {
            Some(n) => Some(n).filter(ok),
            None => (15..=s.len()).rev().find(ok),
        }?;
        Some(s[n - 1].1 + 1)
    })
}

fn find_cards(chars: &[char]) -> Vec<Range<usize>> {
    scan(chars, |i| {
        let s = compact(chars, i, 19, |c| c.is_ascii_digit(), " -");
        if !s.first().is_some_and(|(c, _)| ('2'..='6').contains(c)) {
            return None;
        }
        // Usual lengths first, so an expiry date after the number is not swallowed.
        [16, 15, 14, 13, 19, 18, 17]
            .into_iter()
            .find(|&n| n <= s.len() && boundary(chars, &(i..s[n - 1].1 + 1)) && luhn_valid(&s[..n]))
            .map(|n| s[n - 1].1 + 1)
    })
}

/// Unions the boxes of a match's characters, starting a new one on each line.
fn line_boxes(raw: &[char], range: Range<usize>, rect_of: &dyn Fn(usize) -> Option<Rect>) -> Vec<Rect> {
    let mut out: Vec<Rect> = Vec::new();
    let mut last: Option<Rect> = None;
    for i in range {
        if matches!(raw[i], '\r' | '\n') {
            last = None;
            continue;
        }
        if raw[i].is_whitespace() {
            continue;
        }
        let Some(r) = rect_of(i) else { continue };
        let near = last.is_some_and(|l| {
            let gap = (r.x0 - l.x1).max(l.x0 - r.x1).max(r.y0 - l.y1).max(l.y0 - r.y1);
            gap <= 1.5 * l.width().max(l.height()).max(r.height())
        });
        match out.last_mut().filter(|_| near) {
            Some(b) => *b = b.union(&r),
            None => out.push(r),
        }
        last = Some(r);
    }
    out
}

fn search_chars(raw: &[char], q: &Query, rect_of: &dyn Fn(usize) -> Option<Rect>, to_norm: &dyn Fn(&Rect) -> NormRect) -> Vec<Match> {
    const CONTEXT: usize = 28;
    let f = fold(raw);
    let ranges = match q.kind {
        SearchKind::Text => find_text(&f.chars, q),
        SearchKind::Email => find_emails(&f.chars),
        SearchKind::Iban => find_ibans(&f.chars),
        SearchKind::Card => find_cards(&f.chars),
    };
    ranges
        .into_iter()
        .map(|r| Match {
            before: f.chars[r.start.saturating_sub(CONTEXT)..r.start].iter().collect(),
            text: f.chars[r.clone()].iter().collect(),
            after: f.chars[r.end..(r.end + CONTEXT).min(f.chars.len())].iter().collect(),
            rects: line_boxes(raw, f.source[r.start]..f.source[r.end - 1] + 1, rect_of).iter().map(to_norm).collect(),
        })
        .collect()
}

/// Searches recognized words. A match always covers whole words: where a letter sits inside
/// a word is only an estimate, too weak to decide what gets removed.
fn search_words(words: &[OcrWord], q: &Query) -> Vec<Match> {
    let mut raw = Vec::new();
    let mut owner = Vec::new();
    for (i, w) in words.iter().enumerate() {
        if i > 0 {
            let p = &words[i - 1].rect;
            let overlap = (p.y + p.h).min(w.rect.y + w.rect.h) - p.y.max(w.rect.y);
            raw.push(if overlap < 0.5 * p.h.min(w.rect.h) { '\n' } else { ' ' });
            owner.push(i);
        }
        for c in w.text.chars() {
            raw.push(c);
            owner.push(i);
        }
    }
    let rect_of = |i: usize| {
        let r = &words[owner[i]].rect;
        Some(Rect::new(r.x, r.y, r.x + r.w, r.y + r.h))
    };
    search_chars(&raw, q, &rect_of, &|r| NormRect { x: r.x0, y: r.y0, w: r.width(), h: r.height() })
}

fn to_rect(r: PdfRect) -> Rect {
    Rect::new(r.left().value, r.bottom().value, r.right().value, r.top().value)
}

/// The box to cover for a character: its ink plus its full advance and line height.
pub(super) fn char_rect(c: &PdfPageTextChar) -> Option<Rect> {
    let boxes = [c.loose_bounds(), c.tight_bounds()];
    boxes.into_iter().flatten().map(to_rect).filter(|r| r.area() > 0.0).reduce(|a, b| a.union(&b))
}

/// A page to search: its index, visible box and `/Rotate`, and OCR words if it has any.
pub struct SearchPage<'a> {
    pub index: u32,
    pub bbox: Rect,
    pub rotation: i32,
    pub words: Option<&'a [OcrWord]>,
}

/// Searches pages of one document, in order.
pub fn search_pages(bytes: &[u8], password: Option<&str>, pages: &[SearchPage], q: &Query) -> Result<Vec<PageMatches>, String> {
    let doc = renderer::pdfium()?.load_pdf_from_byte_slice(bytes, password).map_err(|e| e.to_string())?;
    let mut out = Vec::with_capacity(pages.len());
    for p in pages {
        let page = doc.pages().get(p.index as PdfPageIndex).map_err(|e| e.to_string())?;
        let text = page.text().map_err(|e| e.to_string())?;
        let all = text.chars();
        let chars: Vec<_> = all.iter().collect();
        let raw: Vec<char> = chars.iter().map(|c| c.unicode_char().filter(|&c| c != '\0').unwrap_or('\u{fffd}')).collect();
        let visible = raw.iter().filter(|c| !c.is_whitespace()).count();
        let unmapped = raw.iter().filter(|&&c| c == '\u{fffd}' || ('\u{e000}'..='\u{f8ff}').contains(&c)).count();
        let mut found = PageMatches { searchable: visible > 0 && unmapped * 3 < visible, matches: Vec::new() };
        found.matches = search_chars(&raw, q, &|i| char_rect(&chars[i]), &|r| user_rect_to_norm(&p.bbox, p.rotation, r));
        if let Some(words) = p.words {
            found.searchable = true;
            // Pages can have both: skip recognized text that the text layer already covered.
            let covered = |r: &NormRect, by: &[Match]| {
                let (x, y) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
                by.iter().flat_map(|m| &m.rects).any(|b| x >= b.x && x <= b.x + b.w && y >= b.y && y <= b.y + b.h)
            };
            let extra: Vec<Match> = search_words(words, q).into_iter().filter(|m| !m.rects.iter().all(|r| covered(r, &found.matches))).collect();
            found.matches.extend(extra);
        }
        out.push(found);
    }
    Ok(out)
}

/// Reads a redacted document back and returns the (zero-based) pages where a character still
/// lies mostly under one of the page's boxes.
pub fn leftover_text(bytes: &[u8], rects: &[Vec<Rect>]) -> Result<Vec<usize>, String> {
    let doc = renderer::pdfium()?.load_pdf_from_byte_slice(bytes, None).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for (i, boxes) in rects.iter().enumerate().filter(|(_, b)| !b.is_empty()) {
        let page = doc.pages().get(i as PdfPageIndex).map_err(|e| e.to_string())?;
        let text = page.text().map_err(|e| e.to_string())?;
        let under = |c: PdfPageTextChar| {
            if c.unicode_char().is_some_and(|c| c.is_whitespace()) || c.is_generated().unwrap_or(false) {
                return false;
            }
            let (Ok(loose), Ok(tight)) = (c.loose_bounds(), c.tight_bounds()) else { return false };
            let (loose, tight) = (to_rect(loose), to_rect(tight));
            let (x, y) = ((tight.x0 + tight.x1) / 2.0, (tight.y0 + tight.y1) / 2.0);
            boxes.iter().any(|b| {
                x > b.x0 && x < b.x1 && y > b.y0 && y < b.y1 && b.intersection(&loose).is_some_and(|i| i.area() >= 0.5 * loose.area())
            })
        };
        if text.chars().iter().any(under) {
            out.push(i);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hits(kind: SearchKind, needle: &str, hay: &str) -> Vec<String> {
        hits_with(Query { kind, text: needle.into(), ..Default::default() }, hay)
    }

    fn hits_with(q: Query, hay: &str) -> Vec<String> {
        let raw: Vec<char> = hay.chars().collect();
        search_chars(&raw, &q, &|_| None, &|_| NormRect::default()).into_iter().map(|m| m.text).collect()
    }

    #[test]
    fn text_ignores_case_line_breaks_and_typography() {
        assert_eq!(hits(SearchKind::Text, "jane doe", "Jane\r\nDoe, JANE  DOE; Jan Doe"), ["Jane Doe", "JANE DOE"]);
        assert_eq!(hits(SearchKind::Text, "confidential", "confi\u{2}\r\ndential"), ["confidential"]);
        assert_eq!(hits(SearchKind::Text, "office", "O\u{fb03}ce"), ["Office"]);
        assert_eq!(hits(SearchKind::Text, "o'brien", "O\u{2019}Brien"), ["O'Brien"]);
        assert_eq!(hits(SearchKind::Text, "müller", "MÜLLER"), ["MÜLLER"]);
        assert_eq!(hits(SearchKind::Text, "jane doe", "by J A N E D O E"), ["J A N E D O E"]);
        assert!(hits(SearchKind::Text, "therapist", "the rapist").is_empty());
        assert!(hits(SearchKind::Text, "  ", "a b").is_empty());
    }

    #[test]
    fn text_options_narrow_the_match() {
        let q = |match_case, whole_word| Query { text: "Ann".into(), match_case, whole_word, ..Default::default() };
        let hay = "Ann, Anna, ann";
        assert_eq!(hits_with(q(false, false), hay).len(), 3);
        assert_eq!(hits_with(q(true, false), hay), ["Ann", "Ann"]);
        assert_eq!(hits_with(q(false, true), hay), ["Ann", "ann"]);
    }

    #[test]
    fn finds_email_addresses() {
        let hay = "Write to jane.doe+tax@mail.example.co.uk. or <a_b@x.io>, not @home, a@b or 3@4.5";
        assert_eq!(hits(SearchKind::Email, "", hay), ["jane.doe+tax@mail.example.co.uk", "a_b@x.io"]);
    }

    #[test]
    fn finds_ibans_with_a_valid_checksum() {
        let hay = "IBAN: AT61 1904 3002 3457 3201 BIC, DE89370400440532013000; DE89370400440532013001";
        assert_eq!(hits(SearchKind::Iban, "", hay), ["AT61 1904 3002 3457 3201", "DE89370400440532013000"]);
        // Not in the length table: the checksum decides.
        assert_eq!(hits(SearchKind::Iban, "", "SA03 8000 0000 6080 1016 7519"), ["SA03 8000 0000 6080 1016 7519"]);
    }

    #[test]
    fn finds_card_numbers_but_not_other_long_numbers() {
        let hay = "4111 1111 1111 1111 12/26, 3782-822463-10005, 4111 1111 1111 1112, 1234567890123";
        assert_eq!(hits(SearchKind::Card, "", hay), ["4111 1111 1111 1111", "3782-822463-10005"]);
    }

    #[test]
    fn boxes_split_at_line_breaks() {
        let raw: Vec<char> = "ab\ncd".chars().collect();
        let rect_of = |i: usize| {
            let (x, y) = if i < 2 { (500.0 + 10.0 * i as f32, 700.0) } else { (72.0 + 10.0 * (i - 3) as f32, 680.0) };
            Some(Rect::new(x, y, x + 10.0, y + 12.0))
        };
        let b = line_boxes(&raw, 0..5, &rect_of);
        assert_eq!(b, vec![Rect::new(500.0, 700.0, 520.0, 712.0), Rect::new(72.0, 680.0, 92.0, 692.0)]);
    }

    #[test]
    fn recognized_words_are_covered_whole() {
        let word = |t: &str, x: f32| OcrWord { text: t.into(), rect: NormRect { x, y: 0.1, w: 0.1, h: 0.02 } };
        let m = search_words(&[word("Name:", 0.1), word("Doe,", 0.22)], &Query { text: "doe".into(), ..Default::default() });
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].rects.len(), 1);
        assert!((m[0].rects[0].x - 0.22).abs() < 1e-5 && (m[0].rects[0].w - 0.1).abs() < 1e-5);
    }
}
