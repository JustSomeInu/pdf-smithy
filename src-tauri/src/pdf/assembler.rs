//! Multi-document page assembly with lopdf: merge, reorder, duplicate, rotate, crop, split.

use std::collections::{BTreeMap, HashMap, HashSet};

use lopdf::{dictionary, Dictionary, Document, Object, ObjectId};
use serde::{Deserialize, Serialize};

use super::content::{self, rect_to_obj};
use super::forms::{self, FormPage};
use super::geom::{crop_to_user, norm_rotation, Margins, Rect};
use super::markup::{Highlight, Redaction};
use super::ocr::OcrWord;
use super::overlay::Overlay;

/// One page of the output, in output order.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageSpec {
    pub source_id: String,
    /// Zero-based page index in the source document.
    pub page_index: u32,
    /// Extra clockwise rotation applied in the workspace (multiple of 90).
    #[serde(default)]
    pub rotation: i32,
    /// Redaction boxes in the displayed frame (after source + extra rotation).
    #[serde(default)]
    pub redactions: Vec<Redaction>,
    /// Highlighter strokes in the displayed frame.
    #[serde(default)]
    pub highlights: Vec<Highlight>,
    /// Margins to crop, in the displayed frame.
    #[serde(default)]
    pub crop: Option<Margins>,
    /// Pre-computed OCR words (from the OCR drawer), in the source display frame.
    #[serde(default)]
    pub ocr_words: Option<Vec<OcrWord>>,
    /// Text, marks and signatures placed by the user, in the displayed frame.
    #[serde(default)]
    pub overlays: Vec<Overlay>,
}

/// A PDF of one empty page.
pub fn blank_pdf(width: f32, height: f32) -> Document {
    let mut doc = Document::with_version("1.7");
    let pages = doc.new_object_id();
    let page = doc.add_object(dictionary! {
        "Type" => "Page", "Parent" => pages, "Resources" => Dictionary::new(),
        "MediaBox" => vec![0.into(), 0.into(), width.into(), height.into()],
    });
    doc.objects.insert(pages, dictionary! { "Type" => "Pages", "Count" => 1, "Kids" => vec![page.into()] }.into());
    let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages });
    doc.trailer.set("Root", catalog);
    doc
}

/// Where an output page ended up and how to map display coordinates onto it.
#[derive(Debug, Clone)]
pub struct AssembledPage {
    pub page_id: ObjectId,
    /// Visible box before the user's crop was applied.
    pub bbox: Rect,
    pub source_rotation: i32,
    pub total_rotation: i32,
}

/// Loads a document from memory, decrypting it with `password` when given. Fails with
/// `InvalidPassword` when it cannot be decrypted, instead of returning it without objects.
pub fn load_document(bytes: &[u8], password: Option<&str>) -> lopdf::Result<Document> {
    let load = |bytes: &[u8]| match password {
        Some(pw) if !pw.is_empty() => Document::load_mem_with_options(bytes, lopdf::LoadOptions::with_password(pw)),
        _ => Document::load_mem(bytes),
    };
    let mut doc = match load(bytes) {
        // Without a password this returns what the trailer says, which may be all that is needed.
        Err(lopdf::Error::InvalidPassword) => Document::load_mem(bytes)?,
        loaded => loaded?,
    };
    if let Some(bytes) = with_encryption_object(bytes, &doc) {
        doc = load(&bytes)?;
    }
    if doc.trailer.has(b"Encrypt") && !doc.was_encrypted() {
        return Err(lopdf::Error::InvalidPassword);
    }
    Ok(doc)
}

/// lopdf only decrypts files whose trailer refers to the encryption dictionary. For files that
/// have it right in the trailer, this returns a copy with an update appended that makes it an
/// object. Whether the password fits is still decided by lopdf.
fn with_encryption_object(bytes: &[u8], doc: &Document) -> Option<Vec<u8>> {
    let encrypt = doc.trailer.get(b"Encrypt").ok().filter(|e| e.as_dict().is_ok())?;
    let start = bytes.windows(5).position(|w| w == b"%PDF-").unwrap_or(0);
    let id = doc.max_id + 1;
    let mut trailer = lopdf::Dictionary::new();
    for key in [&b"Root"[..], b"Info", b"ID"] {
        if let Ok(v) = doc.trailer.get(key) {
            trailer.set(key, v.clone());
        }
    }
    trailer.set("Encrypt", Object::Reference((id, 0)));
    trailer.set("Size", id as i64 + 1);
    trailer.set("Prev", doc.xref_start as i64);

    let mut out = bytes[start..].to_vec();
    out.push(b'\n');
    let object = out.len();
    out.extend(format!("{id} 0 obj\n").bytes());
    write_object(&mut out, encrypt);
    out.extend(b"\nendobj\n");
    let xref = out.len();
    out.extend(format!("xref\n{id} 1\n{object:010} 00000 n \ntrailer\n").bytes());
    write_object(&mut out, &Object::Dictionary(trailer));
    out.extend(format!("\nstartxref\n{xref}\n%%EOF\n").bytes());
    Some(out)
}

/// Writes the kinds of objects found in trailers and encryption dictionaries.
fn write_object(out: &mut Vec<u8>, o: &Object) {
    match o {
        Object::Name(n) => {
            out.push(b'/');
            for &b in n {
                if b.is_ascii_alphanumeric() { out.push(b) } else { out.extend(format!("#{b:02X}").bytes()) }
            }
        }
        Object::String(s, _) => out.extend(format!("<{}>", s.iter().map(|b| format!("{b:02X}")).collect::<String>()).bytes()),
        Object::Array(a) => {
            out.push(b'[');
            for v in a {
                write_object(out, v);
                out.push(b' ');
            }
            out.push(b']');
        }
        Object::Dictionary(d) => {
            out.extend(b"<<");
            for (k, v) in d.iter() {
                write_object(out, &Object::Name(k.clone()));
                out.push(b' ');
                write_object(out, v);
            }
            out.extend(b">>");
        }
        Object::Integer(i) => out.extend(i.to_string().bytes()),
        Object::Real(r) => out.extend(r.to_string().bytes()),
        Object::Boolean(b) => out.extend(b.to_string().bytes()),
        Object::Reference((n, g)) => out.extend(format!("{n} {g} R").bytes()),
        _ => out.extend(b"null"),
    }
}

/// Builds a new document from `specs`, pulling pages out of `sources` by id.
///
/// Every source used is cloned and renumbered into a shared object space; page dictionaries
/// get their inheritable attributes (`MediaBox`, `CropBox`, `Resources`, `Rotate`) flattened
/// so they survive the move to a new page tree. Pages used more than once are duplicated as
/// new page objects sharing content and resources. Form fields on the pages are put into a new
/// form. Unreachable objects (old page trees, catalogs, outlines) are pruned at the end, and
/// pages left out are removed even when a link or a form field still points at them.
pub fn assemble(sources: &HashMap<String, &Document>, specs: &[PageSpec]) -> Result<(Document, Vec<AssembledPage>), String> {
    let mut out = Document::with_version("1.7");
    let mut page_maps: HashMap<&str, BTreeMap<u32, ObjectId>> = HashMap::new();
    let mut first_info: Option<Object> = None;

    // Import each referenced source once, in first-use order.
    let mut acro_forms: Vec<Option<lopdf::Dictionary>> = Vec::new();
    let mut order: Vec<&str> = Vec::new();
    for s in specs {
        if !order.contains(&s.source_id.as_str()) {
            order.push(&s.source_id);
        }
    }
    for &sid in &order {
        let src = sources.get(sid).ok_or_else(|| format!("unknown source {sid}"))?;
        let mut doc = (*src).clone();
        doc.renumber_objects_with(out.max_id + 1);
        let pages = doc.get_pages();
        for &pid in pages.values() {
            let mut attrs = Vec::new();
            for key in [&b"MediaBox"[..], b"CropBox", b"Resources", b"Rotate"] {
                if let Some(v) = content::inherited(&doc, pid, key) {
                    attrs.push((key.to_vec(), v));
                }
            }
            if let Ok(d) = doc.get_dictionary_mut(pid) {
                for (k, v) in attrs {
                    d.set(k, v);
                }
            }
        }
        if first_info.is_none() {
            first_info = doc.trailer.get(b"Info").ok().cloned();
        }
        acro_forms.push(forms::acro_form(&doc));
        out.max_id = out.max_id.max(doc.max_id);
        out.objects.extend(std::mem::take(&mut doc.objects));
        page_maps.insert(sid, pages.into_iter().map(|(n, id)| (n - 1, id)).collect());
    }

    let pages_id = out.new_object_id();
    // Pristine page dictionaries, so duplicates don't inherit the first copy's edits.
    let mut originals: HashMap<ObjectId, lopdf::Dictionary> = HashMap::new();
    let mut kids = Vec::with_capacity(specs.len());
    let mut assembled = Vec::with_capacity(specs.len());
    let mut form_pages: Vec<FormPage> = Vec::with_capacity(specs.len());

    for spec in specs {
        let src_pid = *page_maps
            .get(spec.source_id.as_str())
            .and_then(|m| m.get(&spec.page_index))
            .ok_or_else(|| format!("page {} not found in {}", spec.page_index + 1, spec.source_id))?;
        let pid = match originals.get(&src_pid) {
            Some(dict) => out.add_object(dict.clone()),
            None => {
                originals.insert(src_pid, out.get_dictionary(src_pid).map_err(|e| e.to_string())?.clone());
                src_pid
            }
        };
        let source = order.iter().position(|s| *s == spec.source_id).unwrap_or(0);
        let copy = specs[..form_pages.len()].iter().filter(|s| s.source_id == spec.source_id && s.page_index == spec.page_index).count();
        form_pages.push(FormPage { page: pid, source, copy });
        let bbox = content::page_box(&out, pid);
        let source_rotation = content::page_rotation(&out, pid);
        let total_rotation = norm_rotation((source_rotation + spec.rotation) as i64);
        let crop = spec.crop.filter(|m| m.top + m.right + m.bottom + m.left > 0.0).map(|m| crop_to_user(&bbox, total_rotation, &m));

        let d = out.get_dictionary_mut(pid).map_err(|e| e.to_string())?;
        d.set("Parent", Object::Reference(pages_id));
        d.set("Rotate", total_rotation as i64);
        if let Some(c) = crop {
            d.set("CropBox", rect_to_obj(&c));
        }
        // Article beads point into the old document's threads.
        d.remove(b"B");
        kids.push(Object::Reference(pid));
        assembled.push(AssembledPage { page_id: pid, bbox, source_rotation, total_rotation });
    }

    let count = kids.len() as i64;
    out.objects.insert(pages_id, Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => kids, "Count" => count }));
    let catalog_id = out.add_object(dictionary! { "Type" => "Catalog", "Pages" => Object::Reference(pages_id) });
    out.trailer.set("Root", Object::Reference(catalog_id));
    if let Some(info) = first_info {
        out.trailer.set("Info", info);
    }
    for pid in page_maps.values().flat_map(|m| m.values()).filter(|id| !originals.contains_key(id)) {
        out.objects.remove(pid);
    }
    forms::rebuild(&mut out, &form_pages, &acro_forms);
    drop_named_links(&mut out);
    out.prune_objects();
    Ok((out, assembled))
}

/// The list of named destinations stays behind with the old catalog, so links by name lead
/// nowhere. The names go too: they are often made from headings and could repeat redacted text.
fn drop_named_links(doc: &mut Document) {
    let is_name = |o: &Object| matches!(o, Object::Name(_) | Object::String(..));
    let names: HashSet<ObjectId> = doc.objects.iter().filter(|(_, o)| is_name(o)).map(|(&id, _)| id).collect();
    let named = |d: &Dictionary, key: &[u8]| d.get(key).is_ok_and(|o| is_name(o) || o.as_reference().is_ok_and(|id| names.contains(&id)));
    let says = |d: &Dictionary, key: &[u8], value: &[u8]| d.get(key).and_then(|v| v.as_name()).is_ok_and(|v| v == value);
    let clean = |d: &mut Dictionary| {
        if says(d, b"Subtype", b"Link") && named(d, b"Dest") {
            d.remove(b"Dest");
        }
        if says(d, b"S", b"GoTo") && named(d, b"D") {
            d.remove(b"D");
        }
    };
    // Annotations and their actions stand in objects of their own or inside one another.
    fn walk(o: &mut Object, clean: &impl Fn(&mut Dictionary)) {
        match o {
            Object::Dictionary(d) => {
                clean(d);
                d.iter_mut().for_each(|(_, o)| walk(o, clean));
            }
            Object::Array(a) => a.iter_mut().for_each(|o| walk(o, clean)),
            _ => {}
        }
    }
    doc.objects.values_mut().for_each(|o| walk(o, &clean));
}

/// Keeps only the pages in `keep` (1-based) of a fully processed document.
pub fn extract_pages(doc: &Document, keep: std::ops::RangeInclusive<u32>) -> Document {
    let mut d = doc.clone();
    let others: Vec<u32> = d.get_pages().keys().copied().filter(|n| !keep.contains(n)).collect();
    d.delete_pages(&others);
    forms::prune(&mut d, false);
    d.prune_objects();
    d
}

/// Removes annotations and interactive form data from every page.
pub fn strip_annotations(doc: &mut Document) -> usize {
    let mut removed = 0;
    let pages: Vec<ObjectId> = doc.get_pages().values().copied().collect();
    for pid in pages {
        if let Ok(d) = doc.get_dictionary_mut(pid) {
            match d.remove(b"Annots") {
                Some(Object::Array(a)) => removed += a.len(),
                Some(_) => removed += 1,
                None => {}
            }
        }
    }
    if let Ok(cat) = doc.catalog_mut() {
        cat.remove(b"AcroForm");
    }
    removed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::testutil::{page_texts, text_pdf};

    fn spec(src: &str, idx: u32) -> PageSpec {
        PageSpec { source_id: src.into(), page_index: idx, ..Default::default() }
    }

    /// Other writers put `/Encrypt` right into the trailer, which lopdf does not read.
    #[test]
    fn encryption_dictionary_in_the_trailer() {
        let encrypted = |user: &str| {
            let mut doc = text_pdf(&["one", "two"]);
            let id = Object::String(b"0123456789abcdef".to_vec(), lopdf::StringFormat::Hexadecimal);
            doc.trailer.set("ID", vec![id.clone(), id]);
            let version = lopdf::EncryptionVersion::V2 { document: &doc, owner_password: "owner", user_password: user, key_length: 128, permissions: lopdf::Permissions::PRINTABLE };
            let state = lopdf::EncryptionState::try_from(version).unwrap();
            doc.encrypt(&state).unwrap();
            let mut bytes = Vec::new();
            doc.save_to(&mut bytes).unwrap();
            // Move the dictionary from its object into the trailer.
            let find = |hay: &[u8], needle: &[u8]| hay.windows(needle.len()).rposition(|w| w == needle).unwrap();
            let id = doc.trailer.get(b"Encrypt").unwrap().as_reference().unwrap();
            let object = find(&bytes, format!("\n{} 0 obj", id.0).as_bytes());
            let from = object + find(&bytes[object..object + 20], b"obj") + 3;
            let to = from + bytes[from..].windows(6).position(|w| w == b"endobj").unwrap();
            let dict = bytes[from..to].to_vec();
            let reference = format!("/Encrypt {} 0 R", id.0);
            let at = find(&bytes, reference.as_bytes());
            bytes.splice(at..at + reference.len(), b"/Encrypt ".iter().copied().chain(dict));
            bytes
        };
        let open = encrypted("");
        assert!(Document::load_mem(&open).unwrap().objects.is_empty(), "lopdf reads these now; with_encryption_object can go");
        assert_eq!(page_texts(&load_document(&open, None).unwrap()), ["one", "two"]);
        let locked = encrypted("secret");
        assert!(matches!(load_document(&locked, None), Err(lopdf::Error::InvalidPassword)));
        assert!(load_document(&locked, Some("wrong")).is_err());
        for password in ["secret", "owner"] {
            assert_eq!(page_texts(&load_document(&locked, Some(password)).unwrap()), ["one", "two"]);
        }
    }

    /// Names of link targets are often headings, and go nowhere in the new file.
    #[test]
    fn links_by_name_leave_no_names_behind() {
        let mut doc = text_pdf(&["one", "two"]);
        let (first, second) = (doc.get_pages()[&1], doc.get_pages()[&2]);
        let name = || Object::string_literal("secret heading");
        let link = |key: &str, value: Object| dictionary! { "Type" => "Annot", "Subtype" => "Link", "Rect" => vec![0.into(), 0.into(), 9.into(), 9.into()], key => value };
        let (text, action) = (doc.add_object(name()), doc.add_object(dictionary! { "S" => "GoTo", "D" => name() }));
        let own = doc.add_object(link("Dest", text.into()));
        let annots: Vec<Object> = vec![
            own.into(),
            link("Dest", "secret".into()).into(),
            link("A", dictionary! { "S" => "GoTo", "D" => name() }.into()).into(),
            link("A", action.into()).into(),
            link("Dest", vec![second.into(), "Fit".into()].into()).into(),
            link("A", dictionary! { "S" => "URI", "URI" => Object::string_literal("https://example.com") }.into()).into(),
        ];
        doc.get_dictionary_mut(first).unwrap().set("Annots", annots);
        let (out, pages) = assemble(&[("a".to_string(), &doc)].into(), &[spec("a", 0), spec("a", 1)]).unwrap();
        let all = format!("{:?}", out.objects);
        assert!(!all.contains("secret"), "{all}");
        let annots = out.get_dictionary(pages[0].page_id).unwrap().get(b"Annots").unwrap().as_array().unwrap();
        assert_eq!(annots.len(), 6);
        assert!(annots[4].as_dict().unwrap().get(b"Dest").unwrap().as_array().is_ok());
        assert!(annots[5].as_dict().unwrap().has(b"A"));
    }

    #[test]
    fn merges_and_reorders_pages_across_documents() {
        let a = text_pdf(&["A1", "A2", "A3"]);
        let b = text_pdf(&["B1", "B2"]);
        let sources: HashMap<String, &Document> = [("a".to_string(), &a), ("b".to_string(), &b)].into_iter().collect();
        let specs = vec![spec("b", 1), spec("a", 0), spec("a", 2), spec("b", 0), spec("a", 1)];
        let (mut doc, pages) = assemble(&sources, &specs).unwrap();
        assert_eq!(pages.len(), 5);
        let mut buf = Vec::new();
        doc.save_to(&mut buf).unwrap();
        let reloaded = Document::load_mem(&buf).unwrap();
        assert_eq!(page_texts(&reloaded), vec!["B2", "A1", "A3", "B1", "A2"]);
    }

    #[test]
    fn duplicates_rotates_and_drops_pages() {
        let a = text_pdf(&["P1", "P2"]);
        let sources: HashMap<String, &Document> = [("a".to_string(), &a)].into_iter().collect();
        let mut rotated = spec("a", 0);
        rotated.rotation = 90;
        // P2 is deleted (absent), P1 appears twice: once rotated.
        let (doc, pages) = assemble(&sources, &[rotated, spec("a", 0)]).unwrap();
        assert_eq!(page_texts(&doc), vec!["P1", "P1"]);
        assert_ne!(pages[0].page_id, pages[1].page_id);
        let rot = |id| doc.get_dictionary(id).unwrap().get(b"Rotate").unwrap().as_i64().unwrap();
        assert_eq!(rot(pages[0].page_id), 90);
        assert_eq!(rot(pages[1].page_id), 0);
    }

    #[test]
    fn split_keeps_one_page_each() {
        let a = text_pdf(&["S1", "S2", "S3"]);
        let sources: HashMap<String, &Document> = [("a".to_string(), &a)].into_iter().collect();
        let (doc, _) = assemble(&sources, &[spec("a", 0), spec("a", 1), spec("a", 2)]).unwrap();
        for n in 1..=3 {
            let single = extract_pages(&doc, n..=n);
            assert_eq!(page_texts(&single), vec![format!("S{n}")]);
        }
        assert_eq!(page_texts(&extract_pages(&doc, 2..=3)), vec!["S2", "S3"]);
    }

    #[test]
    fn crop_sets_a_crop_box_inside_the_media_box() {
        let a = text_pdf(&["C"]);
        let sources: HashMap<String, &Document> = [("a".to_string(), &a)].into_iter().collect();
        let mut s = spec("a", 0);
        s.crop = Some(Margins { top: 0.1, right: 0.1, bottom: 0.1, left: 0.1 });
        let (doc, pages) = assemble(&sources, &[s]).unwrap();
        let crop = content::page_box(&doc, pages[0].page_id);
        assert!((crop.x0 - 61.2).abs() < 0.5 && (crop.y1 - 712.8).abs() < 0.5, "{crop:?}");
    }
}
