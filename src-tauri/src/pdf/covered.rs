//! What a redaction box covers, to keep it out of the bookmark titles.
//!
//! The redactor cleans pages. A title is text of its own and may name the very person whose
//! name is removed from the page, so the words under all boxes are read before they are
//! removed and every title is held against them.

use lopdf::{decode_text_string, Document};
use pdfium_render::prelude::*;

use super::content::{self, dict_get, resolve, resolve_dict};
use super::geom::{norm_rect_to_user, user_rect_to_norm, NormRect, Rect};
use super::redactor::glyph_hit;
use super::renderer;
use super::search::{char_rect, fold};

/// A page of the assembled document, before anything is removed from it.
pub struct CoveredPage<'a> {
    pub page: &'a super::assembler::AssembledPage,
    pub boxes: Vec<Rect>,
}

/// Words that say nothing about the text they were taken from. As the only word of a box they
/// still count.
const COMMON: &str = "\
 about above after again against also among another because been before being below between both chapter contents could \
 does down during each from have having here into introduction more most only other over page part same section should some such \
 table than that their them then there these they this those through under until upon very were what when where which \
 while will with within without would your annex appendix \
 aber alle allem allen aller alles als also ander andere anderen auch auf aus bei beim bin bis bist dadurch daher damit dann \
 das dass dein dem den denn der des dessen deshalb die dies diese diesem diesen dieser dieses doch dort durch ein eine einem \
 einen einer eines einige er es etwas euer fur gegen hat hatte haben hier hinter ich ihr ihre ihrem ihren ihrer im in ist \
 jede jedem jeden jeder jedes jetzt kann kein keine konnen man mehr mein mit muss nach nicht nichts noch nun nur ob oder \
 ohne sehr sein seine seinem seinen seiner sich sie sind so solche soll sollen sondern sonst uber um und uns unser unter vom \
 von vor wahrend war waren was weg weil weiter welche wenn wer werde werden wie wieder will wir wird wo wurde wurden zu zum \
 zur zwar zwischen abschnitt anhang einleitung inhalt kapitel seite teil \
 the and for are but not you all any can had has his her its may nor our out own she too was who why how one two \
 mr mrs ms dr of to at by on or an as be do he if is it me my no up us we am go a b c d e f g h i j k l m n o p q r s t u v w x y z";

/// Letters in the form they are compared in: no case, no accents, and one spelling for umlauts
/// (`Müller`, `Mueller` and `Muller` are the same).
fn plain(text: &str) -> Vec<char> {
    let raw: Vec<char> = text.chars().collect();
    let mut out: Vec<char> = Vec::with_capacity(raw.len());
    for c in fold(&raw).chars.into_iter().flat_map(char::to_lowercase) {
        let base = match c {
            '\u{300}'..='\u{36f}' => continue,
            'ß' => {
                out.push('s');
                's'
            }
            'à'..='å' | 'ā' | 'ă' | 'ą' | 'æ' => 'a',
            'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => 'c',
            'ď' | 'đ' | 'ð' => 'd',
            'è'..='ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => 'e',
            'ĝ' | 'ğ' | 'ġ' | 'ģ' => 'g',
            'ì'..='ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => 'i',
            'ĺ' | 'ļ' | 'ľ' | 'ł' => 'l',
            'ñ' | 'ń' | 'ņ' | 'ň' => 'n',
            'ò'..='ö' | 'ø' | 'ō' | 'ŏ' | 'ő' | 'œ' => 'o',
            'ŕ' | 'ŗ' | 'ř' => 'r',
            'ś' | 'ŝ' | 'ş' | 'š' | 'ș' => 's',
            'ţ' | 'ť' | 'ț' => 't',
            'ù'..='ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => 'u',
            'ý' | 'ÿ' => 'y',
            'ź' | 'ż' | 'ž' => 'z',
            c => c,
        };
        if base == 'e' && matches!(out.last(), Some('a' | 'o' | 'u')) {
            continue;
        }
        out.push(base);
    }
    out
}

fn words(plain: &[char]) -> Vec<String> {
    plain.split(|c| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(|w| w.iter().collect()).collect()
}

/// The texts found under the boxes of a job.
#[derive(Debug, Default)]
pub struct Covered {
    texts: Vec<Vec<String>>,
}

impl Covered {
    pub fn add(&mut self, text: &str) {
        let words = words(&plain(text));
        if !words.is_empty() && !self.texts.contains(&words) {
            self.texts.push(words);
        }
    }

    /// Whether a title repeats covered text, or enough of it to give it away.
    pub fn found_in(&self, title: &str) -> bool {
        const LONG: usize = 4;
        let title = words(&plain(title));
        let joined = title.concat();
        let common = |w: &str| COMMON.split_whitespace().any(|c| c == w);
        let long = |w: &str| w.chars().count() >= LONG;
        self.texts.iter().any(|text| {
            let all = text.concat();
            // The whole text, however it is spaced.
            if if long(&all) { joined.contains(&all) } else { title.windows(text.len()).any(|t| t == text) } {
                return true;
            }
            text.iter().filter(|w| !common(w)).any(|w| if long(w) { joined.contains(w.as_str()) } else { w.chars().count() > 1 && !short_number(w) && title.contains(w) })
                || title.iter().any(|w| long(w) && !common(w) && all.contains(w.as_str()))
        })
    }
}

/// `7` or `12`, which stand in many titles for no reason to do with the page.
fn short_number(w: &str) -> bool {
    w.len() < 3 && w.chars().all(|c| c.is_ascii_digit())
}

/// Reads what the boxes cover. Also returns the pages (by index) where a box covers something
/// that is not readable text, such as a scan.
pub fn read(bytes: &[u8], doc: &Document, pages: &[CoveredPage]) -> Result<(Covered, Vec<usize>), String> {
    let mut out = Covered::default();
    let mut unread = Vec::new();
    let file = renderer::pdfium()?.load_pdf_from_byte_slice(bytes, None).map_err(|e| e.to_string())?;
    for (i, p) in pages.iter().enumerate().filter(|(_, p)| !p.boxes.is_empty()) {
        annotation_texts(doc, p, &mut out);
        let page = file.pages().get(i as PdfPageIndex).map_err(|e| e.to_string())?;
        let text = page.text().map_err(|e| e.to_string())?;
        let chars: Vec<(char, Option<Rect>)> = text.chars().iter().map(|c| (c.unicode_char().unwrap_or('\u{fffd}'), char_rect(&c))).collect();
        let raw: Vec<char> = chars.iter().map(|c| c.0).collect();
        let folded = fold(&raw);
        let solid = |c: char| !c.is_whitespace() && !c.is_control();
        let hit: Vec<bool> = chars.iter().map(|(c, r)| solid(*c) && r.is_some_and(|r| glyph_hit(&p.boxes, &r))).collect();
        let mut readable: Vec<Rect> = Vec::new();
        for (c, r) in chars.iter().zip(&hit).filter(|(_, &h)| h).map(|(c, _)| c) {
            // Characters without a meaning are as good as a picture of them.
            if !matches!(c, '\u{fffd}' | '\u{e000}'..='\u{f8ff}') {
                readable.extend(*r);
            }
        }
        // Whole words, also where a box covers only a part.
        let word: Vec<bool> = {
            let mut word: Vec<bool> = folded.source.iter().map(|&s| hit[s]).collect();
            let letter = |k: usize| folded.chars[k].is_alphanumeric();
            for k in 1..word.len() {
                word[k] |= word[k - 1] && letter(k) && letter(k - 1);
            }
            for k in (1..word.len()).rev() {
                word[k - 1] |= word[k] && letter(k) && letter(k - 1);
            }
            word
        };
        let mut run = String::new();
        for (k, &c) in folded.chars.iter().enumerate() {
            if word[k] {
                run.push(c);
            } else if c.is_whitespace() {
                run.push(' ');
            } else {
                out.add(&std::mem::take(&mut run));
            }
        }
        out.add(&run);
        if shows_more_than(&page, p, &readable)? {
            unread.push(i);
        }
    }
    Ok((out, unread))
}

/// Notes, link targets and field values are not page text, but go with the annotation a box
/// covers.
fn annotation_texts(doc: &Document, p: &CoveredPage, out: &mut Covered) {
    let annots = doc.get_dictionary(p.page.page_id).ok().and_then(|d| dict_get(doc, d, b"Annots")).and_then(|a| a.as_array().ok());
    for a in annots.into_iter().flatten().filter_map(|a| resolve_dict(doc, a)) {
        let rect = a.get(b"Rect").ok().and_then(|r| content::obj_to_rect(doc, r));
        if !rect.is_some_and(|r| p.boxes.iter().any(|b| b.intersects(&r))) {
            continue;
        }
        let action = dict_get(doc, a, b"A").and_then(|a| a.as_dict().ok());
        let parent = dict_get(doc, a, b"Parent").and_then(|a| a.as_dict().ok());
        let texts = [(Some(a), &b"Contents"[..]), (Some(a), b"V"), (Some(a), b"Dest"), (parent, b"V"), (action, b"URI"), (action, b"D")];
        for o in texts.into_iter().filter_map(|(d, key)| dict_get(doc, d?, key)) {
            if let Ok(text) = decode_text_string(resolve(doc, o)) {
                out.add(&text);
            }
        }
    }
}

/// Whether something is to be seen under the boxes apart from the characters at `known`. Plain
/// areas and lines that run right through a box do not count.
fn shows_more_than(page: &PdfPage, p: &CoveredPage, known: &[Rect]) -> Result<bool, String> {
    const DPI: f32 = 110.0;
    const LEAST: usize = 10;
    let turned = p.page.total_rotation.rem_euclid(180) != 0;
    let (w, h) = if turned { (p.page.bbox.height(), p.page.bbox.width()) } else { (p.page.bbox.width(), p.page.bbox.height()) };
    let scale = (DPI / 72.0).min(3000.0 / w.max(h).max(1.0));
    let size = ((w * scale).round().max(8.0) as Pixels, (h * scale).round().max(8.0) as Pixels);
    let cfg = PdfRenderConfig::new().set_target_size(size.0, size.1).render_form_data(true).render_annotations(true);
    let img = page.render_with_config(&cfg).and_then(|b| b.as_image()).map_err(|e| e.to_string())?.to_luma8();
    let pixels = |r: &Rect, pad: i64| {
        let n = user_rect_to_norm(&p.page.bbox, p.page.total_rotation, r);
        let edge = |v: f32, size: u32, pad: i64| ((v * size as f32).round() as i64 + pad).clamp(0, size as i64) as usize;
        (edge(n.x, img.width(), -pad)..edge(n.x + n.w, img.width(), pad), edge(n.y, img.height(), -pad)..edge(n.y + n.h, img.height(), pad))
    };
    let mut skip = vec![false; (img.width() * img.height()) as usize];
    let at = |x: usize, y: usize| y * img.width() as usize + x;
    for r in known {
        let (xs, ys) = pixels(r, 2);
        for y in ys {
            xs.clone().for_each(|x| skip[at(x, y)] = true);
        }
    }
    Ok(p.boxes.iter().any(|b| {
        let (xs, ys) = pixels(b, 0);
        let mut values: Vec<u8> = ys.clone().flat_map(|y| xs.clone().map(move |x| (x, y))).map(|(x, y)| img.get_pixel(x as u32, y as u32)[0]).collect();
        if values.is_empty() {
            return false;
        }
        let middle = values.len() / 2;
        let ground = *values.select_nth_unstable(middle).1;
        let ink = |x: usize, y: usize| img.get_pixel(x as u32, y as u32)[0].abs_diff(ground) > 40;
        let through = |n: usize, of: usize| n * 10 >= of * 9;
        let rows: Vec<bool> = ys.clone().map(|y| through(xs.clone().filter(|&x| ink(x, y)).count(), xs.len())).collect();
        let columns: Vec<bool> = xs.clone().map(|x| through(ys.clone().filter(|&y| ink(x, y)).count(), ys.len())).collect();
        let left = ys.clone().flat_map(|y| xs.clone().map(move |x| (x, y))).filter(|&(x, y)| ink(x, y) && !skip[at(x, y)] && !rows[y - ys.start] && !columns[x - xs.start]).count();
        left >= LEAST
    }))
}

/// Adds words recognized on a scan, or placed by the user, that a box touches.
pub fn add_placed<'a>(out: &mut Covered, p: &CoveredPage, rotation: i32, texts: impl Iterator<Item = (&'a str, NormRect)>) {
    let mut run = String::new();
    for (text, rect) in texts {
        let r = norm_rect_to_user(&p.page.bbox, rotation, &rect);
        if p.boxes.iter().any(|b| b.intersects(&r)) {
            run.push_str(text);
            run.push(' ');
        } else {
            out.add(&std::mem::take(&mut run));
        }
    }
    out.add(&run);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn covered(texts: &[&str]) -> Covered {
        let mut c = Covered::default();
        texts.iter().for_each(|t| c.add(t));
        c
    }

    #[test]
    fn titles_that_repeat_covered_text_are_found() {
        let c = covered(&["Jane Willis", "AT61 1904 3002 3457 3201", "Jürgen Groß", "Li", "The offer to Kowalski-Meyer ends in May"]);
        for t in [
            "Letter to Jane Willis",
            "WILLIS, J.",
            "Janes Akte",
            "J a n e  W i l l i s",
            "IBAN AT611904300234573201",
            "Konto 3201",
            "Juergen",
            "Ju\u{308}rgen",
            "Fall Gross",
            "Herr Li",
            "kowalski",
            "Meyers offer",
        ] {
            assert!(c.found_in(t), "{t}");
        }
        for t in ["Chapter 1", "The end", "List of offices in the list", "Lieferung", "Annex 19", "", "2024"] {
            assert!(!c.found_in(t), "{t}");
        }
    }

    #[test]
    fn a_box_over_one_common_word_or_number_counts() {
        assert!(covered(&["Page"]).found_in("Mr Page"));
        assert!(covered(&["42"]).found_in("Aged 42"));
        assert!(!covered(&["42"]).found_in("Item 421"));
        assert!(!covered(&["Item 42 of the list"]).found_in("Chapter 42"));
        assert!(!covered(&[" - "]).found_in("Chapter 42"));
    }
}
