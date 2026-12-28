//! The result of a comparison as a PDF of its own: both versions of a page on one landscape
//! sheet, with the differences marked.
//!
//! The pages are put on the sheets as they are, not as pictures, so text stays sharp and can be
//! searched. What lies on top of a page (comments, filled in form fields) is made part of it
//! first, because only the page's own content can be placed on a sheet.

use std::collections::{HashMap, HashSet};

use lopdf::{dictionary, Dictionary, Document, Object, ObjectId, Stream};
use pdfium_render::prelude::*;
use serde::Deserialize;

use super::assembler::{self, PageSpec};
use super::content;
use super::geom::{display_to_user, Matrix, NormRect};
use super::overlay;
use super::renderer;
use super::textfont::{self, font};

/// One of the two documents, already decrypted.
pub struct Side<'a> {
    pub name: &'a str,
    pub doc: &'a Document,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Mark {
    pub rect: NormRect,
    /// Looks different, as opposed to different words.
    pub visual: bool,
}

/// A page of either document next to its counterpart, by zero-based page index.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sheet {
    pub a: Option<u32>,
    pub b: Option<u32>,
    pub marks_a: Vec<Mark>,
    pub marks_b: Vec<Mark>,
    /// What is different, in a few words.
    pub note: String,
}

/// The words printed on every sheet, in the user's language.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Labels {
    pub before: String,
    pub after: String,
    pub missing_a: String,
    pub missing_b: String,
    pub removed: String,
    pub added: String,
    pub visual: String,
}

const MARGIN: f32 = 24.0;
const GAP: f32 = 16.0;
const HEADER: f32 = 22.0;
const FOOTER: f32 = 20.0;
const TEXT: f32 = 9.0;
const SMALL: f32 = 8.0;

const INK: &str = "0.12 0.14 0.18";
const DIM: &str = "0.40 0.44 0.50";
// The colours of the marks in the app.
const REMOVED: &str = "1 0.353 0.647";
const ADDED: &str = "0.063 0.725 0.506";
const VISUAL: &str = "0.961 0.620 0.043";

/// `sheets` must name each page of a document at most once.
pub fn build(a: &Side, b: &Side, sheets: &[Sheet], labels: &Labels) -> Result<Document, String> {
    let chosen = |of: fn(&Sheet) -> Option<u32>| -> Vec<u32> { sheets.iter().filter_map(of).collect() };
    let (pages_a, pages_b) = (chosen(|s| s.a), chosen(|s| s.b));
    if pages_a.is_empty() && pages_b.is_empty() {
        return Err("There are no pages to export".into());
    }
    let (total_a, total_b) = (a.doc.get_pages().len(), b.doc.get_pages().len());
    let (doc_a, doc_b) = (flattened(a.doc, &pages_a)?, flattened(b.doc, &pages_b)?);
    let sources = HashMap::from([("a".to_string(), &doc_a), ("b".to_string(), &doc_b)]);
    let spec = |id: &str, page_index: u32| PageSpec { source_id: id.into(), page_index, ..Default::default() };
    let specs: Vec<PageSpec> = pages_a.iter().map(|&i| spec("a", i)).chain(pages_b.iter().map(|&i| spec("b", i))).collect();
    let (mut doc, placed) = assembler::assemble(&sources, &specs)?;
    let ids: Vec<ObjectId> = placed.iter().map(|p| p.page_id).collect();

    let (width, height) = paper(&doc, ids[0]);
    let forms: Vec<Placeable> = ids.iter().map(|&id| placeable(&mut doc, id)).collect();
    let (mut next_a, mut next_b) = (forms[..pages_a.len()].iter(), forms[pages_a.len()..].iter());

    let text_font = textfont::embed(&mut doc);
    // Letters below a mark stay as dark as they are.
    let faint = doc.add_object(dictionary! { "Type" => "ExtGState", "BM" => "Multiply", "ca" => 0.2 });
    let root = doc.new_object_id();
    let mut kids = Vec::with_capacity(sheets.len());
    for sheet in sheets {
        let half = (width - 2.0 * MARGIN - GAP) / 2.0;
        let room = height - 2.0 * MARGIN - HEADER - FOOTER;
        let pair = [
            (sheet.a.and_then(|_| next_a.next()), sheet.a, &sheet.marks_a, a.name, total_a, &labels.before, &labels.missing_a, REMOVED),
            (sheet.b.and_then(|_| next_b.next()), sheet.b, &sheet.marks_b, b.name, total_b, &labels.after, &labels.missing_b, ADDED),
        ];
        // Both at the same scale, so that a page that grew looks bigger.
        let shown = || pair.iter().filter_map(|p| p.0);
        let scale = shown().map(|f| (half / f.w).min(room / f.h)).fold(f32::INFINITY, f32::min);
        let (stand_w, stand_h) = shown().next().map_or((half, room), |f| (f.w * scale, f.h * scale));

        let mut ops = String::new();
        let mut xobjects = Dictionary::new();
        for (n, (form, page, marks, name, total, label, missing, tone)) in pair.into_iter().enumerate() {
            let left = MARGIN + n as f32 * (half + GAP);
            let top = height - MARGIN - HEADER;
            let number = page.map(|p| format!("{} / {total}", p + 1)).unwrap_or_default();
            let number_w = width_of(&number, TEXT);
            ops += &line(&fit(&format!("{label}: {name}"), TEXT, half - number_w - 12.0), left, top + 8.0, TEXT, INK);
            ops += &line(&number, left + half - number_w, top + 8.0, TEXT, DIM);

            let (w, h) = form.map_or((stand_w, stand_h), |f| (f.w * scale, f.h * scale));
            let x = left + (half - w) / 2.0;
            let frame = format!("{x:.3} {:.3} {w:.3} {h:.3} re", top - h);
            let Some(form) = form else {
                ops += &format!("q 0.8 G 0.5 w [3 3] 0 d {frame} S Q\n");
                let text = fit(missing, TEXT, w - 12.0);
                ops += &line(&text, x + (w - width_of(&text, TEXT)) / 2.0, top - h / 2.0, TEXT, DIM);
                continue;
            };
            let key = format!("Page{n}");
            xobjects.set(key.clone(), Object::Reference(form.id));
            let place = form.to_unit.then(&Matrix::new(w, 0.0, 0.0, -h, x, top));
            ops += &format!("q 1 g {frame} f Q\nq\n{}/{key} Do\nQ\nq 0.75 G 0.5 w {frame} S Q\n", overlay::cm(&place));
            for m in marks {
                let color = if m.visual { VISUAL } else { tone };
                let r = &m.rect;
                let rect = format!("{:.3} {:.3} {:.3} {:.3} re", x + r.x * w, top - (r.y + r.h) * h, r.w * w, r.h * h);
                ops += &marked(&rect, color);
            }
        }

        let mut right = width - MARGIN;
        for (text, color) in [(&labels.visual, VISUAL), (&labels.added, ADDED), (&labels.removed, REMOVED)] {
            right -= width_of(text, SMALL);
            ops += &line(text, right, MARGIN, SMALL, DIM);
            right -= 11.0;
            ops += &marked(&format!("{right:.3} {:.3} 7 7 re", MARGIN - 0.6), color);
            right -= 12.0;
        }
        ops += &line(&fit(&sheet.note, SMALL, right - MARGIN), MARGIN, MARGIN, SMALL, INK);

        let contents = doc.add_object(content::new_content_stream(ops.into_bytes()));
        let resources = dictionary! {
            "XObject" => xobjects, "Font" => dictionary! { "Text" => text_font }, "ExtGState" => dictionary! { "Faint" => faint },
        };
        kids.push(Object::Reference(doc.add_object(dictionary! {
            "Type" => "Page", "Parent" => root, "Resources" => resources, "Contents" => contents,
            "MediaBox" => vec![0.into(), 0.into(), width.into(), height.into()],
        })));
    }
    doc.objects.insert(root, dictionary! { "Type" => "Pages", "Count" => kids.len() as i64, "Kids" => kids }.into());
    let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => root });
    doc.trailer.set("Root", catalog);
    // Author and title of the first file say nothing about this one.
    doc.trailer.remove(b"Info");
    doc.prune_objects();
    Ok(doc)
}

/// Landscape Letter for Letter pages, otherwise A4.
fn paper(doc: &Document, page: ObjectId) -> (f32, f32) {
    let b = content::page_box(doc, page);
    if renderer::paper_name(b.width(), b.height()) == "Letter" { (792.0, 612.0) } else { (841.89, 595.28) }
}

/// A page as something that can be drawn on another one.
struct Placeable {
    id: ObjectId,
    /// Size as displayed.
    w: f32,
    h: f32,
    /// From the page's own space to shares of the displayed page, y down.
    to_unit: Matrix,
}

fn placeable(doc: &mut Document, page: ObjectId) -> Placeable {
    let (bbox, rotation) = (content::page_box(doc, page), content::page_rotation(doc, page));
    let (open, extra) = content::page_operations(doc, page).map(|c| content::unbalanced(&c.operations)).unwrap_or_default();
    let mut data = b"q\n".repeat(extra);
    data.extend(doc.get_page_content(page));
    data.push(b'\n');
    data.extend(b"Q\n".repeat(open));
    let mut dict = dictionary! {
        "Type" => "XObject", "Subtype" => "Form", "BBox" => content::rect_to_obj(&bbox),
        "Resources" => content::page_resources(doc, page),
    };
    if let Some(group) = doc.get_dictionary(page).ok().and_then(|d| d.get(b"Group").ok()) {
        dict.set("Group", group.clone());
    }
    let mut stream = Stream::new(dict, data);
    let _ = stream.compress();
    let id = doc.add_object(stream);
    let at = |u: f32, v: f32| display_to_user(&bbox, rotation, u, v);
    let (o, x, y) = (at(0.0, 0.0), at(1.0, 0.0), at(0.0, 1.0));
    let to_unit = Matrix::new(x.0 - o.0, x.1 - o.1, y.0 - o.0, y.1 - o.1, o.0, o.1).inverse().unwrap_or(Matrix::IDENTITY);
    let (w, h) = if rotation % 180 == 0 { (bbox.width(), bbox.height()) } else { (bbox.height(), bbox.width()) };
    Placeable { id, w: w.max(1.0), h: h.max(1.0), to_unit }
}

/// A copy in which everything visible on the chosen pages is part of their content.
fn flattened(source: &Document, pages: &[u32]) -> Result<Document, String> {
    const HIDDEN: i64 = 2;
    const PRINT: i64 = 4;
    const NO_VIEW: i64 = 32;
    let mut doc = source.clone();
    let chosen: HashSet<u32> = pages.iter().map(|p| p + 1).collect();
    let mut found = Vec::new();
    for (_, page) in doc.get_pages().into_iter().filter(|(n, _)| chosen.contains(n)) {
        let Some(list) = doc.get_dictionary(page).ok().and_then(|d| content::dict_get(&doc, d, b"Annots")).and_then(|o| o.as_array().ok()).cloned() else { continue };
        let notes: Vec<Dictionary> = list.iter().filter_map(|o| content::resolve_dict(&doc, o).cloned()).collect();
        found.push((page, notes));
    }
    let on_top = |d: &Dictionary| d.get(b"Subtype").and_then(|s| s.as_name()).is_ok_and(|s| s != b"Link" && s != b"Popup");
    if !found.iter().any(|(_, notes)| notes.iter().any(on_top)) {
        return Ok(doc);
    }
    // pdfium keeps what is meant for paper. Wanted is what the screen shows.
    for (page, notes) in found {
        let notes: Vec<Object> = notes
            .into_iter()
            .map(|mut d| {
                let flags = content::dict_get(&doc, &d, b"F").and_then(|f| f.as_i64().ok()).unwrap_or(0);
                d.set("F", if flags & (HIDDEN | NO_VIEW) == 0 { flags | PRINT } else { flags & !PRINT });
                doc.add_object(d).into()
            })
            .collect();
        doc.get_dictionary_mut(page).map_err(|e| e.to_string())?.set("Annots", notes);
    }
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).map_err(|e| e.to_string())?;
    let fail = |e: PdfiumError| e.to_string();
    let open = renderer::pdfium()?.load_pdf_from_byte_slice(&bytes, None).map_err(fail)?;
    for &i in pages {
        open.pages().get(i as PdfPageIndex).map_err(fail)?.flatten().map_err(fail)?;
    }
    let bytes = open.save_to_bytes().map_err(fail)?;
    assembler::load_document(&bytes, None).map_err(|e| e.to_string())
}

/// What the font cannot print becomes a question mark: file names can have any character.
fn printable(text: &str) -> String {
    text.chars().map(|c| if font().glyph(c).is_some() { c } else { '?' }).collect()
}

fn width_of(text: &str, size: f32) -> f32 {
    font().width(&printable(text)) * size
}

/// The text, cut off with an ellipsis where it gets too wide.
fn fit(text: &str, size: f32, room: f32) -> String {
    if width_of(text, size) <= room {
        return text.to_string();
    }
    let mut chars: Vec<char> = text.chars().collect();
    while chars.pop().is_some() {
        let cut = format!("{}…", chars.iter().collect::<String>().trim_end());
        if width_of(&cut, size) <= room {
            return cut;
        }
    }
    String::new()
}

/// A box with a faint filling and a solid border.
fn marked(rect: &str, color: &str) -> String {
    format!("q {color} rg /Faint gs {rect} f Q\nq {color} RG 0.6 w {rect} S Q\n")
}

/// Leaves the colour as it was: a page starts with black unless it says otherwise.
fn line(text: &str, x: f32, y: f32, size: f32, color: &str) -> String {
    let codes: String = printable(text).chars().filter_map(|c| font().glyph(c)).map(|(g, _)| format!("{g:04X}")).collect();
    format!("q BT /Text {size} Tf {color} rg {x:.3} {y:.3} Td <{codes}> Tj ET Q\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::geom::{user_rect_to_norm, Rect};
    use crate::pdf::testutil::{form_pdf, text_pdf, with_metadata};

    fn labels() -> Labels {
        let s = |s: &str| s.to_string();
        Labels { before: s("Before"), after: s("After"), missing_a: s("Not in the first"), missing_b: s("Not in the second"), removed: s("Removed"), added: s("New"), visual: s("Looks") }
    }

    fn sheet(a: Option<u32>, b: Option<u32>) -> Sheet {
        Sheet { a, b, marks_a: vec![], marks_b: vec![], note: "Note".into() }
    }

    fn save(doc: &Document) -> Vec<u8> {
        let mut bytes = Vec::new();
        doc.clone().save_to(&mut bytes).unwrap();
        bytes
    }

    /// The text of every page as pdfium reads it.
    fn texts(bytes: &[u8]) -> Vec<String> {
        let doc = renderer::pdfium().unwrap().load_pdf_from_byte_slice(bytes, None).unwrap();
        let texts = doc.pages().iter().map(|p| p.text().unwrap().all()).collect();
        texts
    }

    #[test]
    fn puts_both_versions_on_one_sheet() {
        if !renderer::init(None) {
            eprintln!("pdfium not available; skipping");
            return;
        }
        let (mut a, b) = (text_pdf(&["alpha", "gone", "secret"]), text_pdf(&["beta", "fresh"]));
        with_metadata(&mut a);
        let sheets = [sheet(Some(0), Some(1)), sheet(Some(1), None), sheet(None, Some(0))];
        let doc = build(&Side { name: "old 合.pdf", doc: &a }, &Side { name: "new.pdf", doc: &b }, &sheets, &labels()).unwrap();
        let bytes = save(&doc);
        let t = texts(&bytes);
        assert_eq!(t.len(), 3);
        for (page, words) in t.iter().zip([["alpha", "fresh", "Before: old ?.pdf", "1 / 3"], ["gone", "Not in the second", "After: new.pdf", "2 / 3"], ["beta", "Not in the first", "Note", "1 / 2"]]) {
            words.iter().for_each(|w| assert!(page.contains(w), "{w} in {page}"));
        }
        assert!(!t.concat().contains("secret"), "a page that is not shown is not in the file");
        assert!(doc.trailer.get(b"Info").is_err());
        assert!(build(&Side { name: "a", doc: &a }, &Side { name: "b", doc: &b }, &[], &labels()).is_err());
    }

    /// Marks sit on the words also when the page is turned and cropped.
    #[test]
    fn marks_lie_where_the_words_are() {
        if !renderer::init(None) {
            eprintln!("pdfium not available; skipping");
            return;
        }
        for rotation in [0, 90, 180, 270] {
            let mut a = text_pdf(&["MMMM"]);
            let page = *a.get_pages().values().next().unwrap();
            a.get_dictionary_mut(page).unwrap().set("Rotate", rotation);
            a.get_dictionary_mut(page).unwrap().set("CropBox", vec![20.into(), 300.into(), 500.into(), 780.into()]);
            let word = Rect::new(72.0, 700.0, 152.0, 718.0);
            let rect = user_rect_to_norm(&content::page_box(&a, page), rotation, &word);
            let mut s = sheet(Some(0), None);
            s.marks_a = vec![Mark { rect, visual: false }];
            let doc = build(&Side { name: "a", doc: &a }, &Side { name: "b", doc: &a }, &[s], &labels()).unwrap();
            let img = renderer::render_page(&save(&doc), None, 0, 1684, 0).unwrap().to_rgb8();
            // Bounds and number of the pixels on the page itself, inside its frame.
            let find = |f: &dyn Fn(&[u8; 3]) -> bool| {
                let hits = img.enumerate_pixels().filter(|(x, y, p)| (55..800).contains(x) && (100..1050).contains(y) && f(&p.0));
                hits.fold(([u32::MAX, u32::MAX, 0, 0], 0), |(b, n), (x, y, _)| ([b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)], n + 1))
            };
            let (dark, letters) = find(&|p| p.iter().all(|&v| v < 60));
            let (pink, marked) = find(&|p| p[0] > 240 && p[1] < 235 && p[2] > 200);
            assert!(letters > 20 && marked > 500, "{rotation}: {letters} {marked}");
            assert!(dark[0] >= pink[0] && dark[1] >= pink[1] && dark[2] <= pink[2] && dark[3] <= pink[3], "{rotation}: {dark:?} in {pink:?}");
        }
    }

    #[test]
    fn filled_in_fields_are_shown() {
        if !renderer::init(None) {
            eprintln!("pdfium not available; skipping");
            return;
        }
        let mut a = form_pdf();
        crate::pdf::forms::fill(&mut a, &HashMap::from([("person.name".to_string(), vec!["Miller".to_string()])]));
        let b = text_pdf(&["plain"]);
        let doc = build(&Side { name: "a", doc: &a }, &Side { name: "b", doc: &b }, &[sheet(Some(0), Some(0)), sheet(Some(1), None)], &labels()).unwrap();
        let t = texts(&save(&doc));
        assert!(t[0].contains("Miller") && t[1].contains("Miller"), "{t:?}");
        assert!(!doc.objects.values().any(|o| o.as_dict().is_ok_and(|d| d.has(b"FT"))), "no form is left");
    }
}
