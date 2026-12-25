//! Bookmarks (the document outline): read from the sources, kept as a flat list with levels
//! while the user edits them, and written anew into every exported file.
//!
//! Nothing of an old outline is copied. An exported bookmark is a title, a page and a height
//! on it; colours, actions, named destinations and links into the structure tree are left
//! behind, so they cannot carry anything along.

use std::collections::{BTreeMap, HashSet};

use lopdf::{decode_text_string, dictionary, text_string, Dictionary, Document, Object, ObjectId};
use serde::{Deserialize, Serialize};

use super::assembler::AssembledPage;
use super::content::{dict_get, get_name, page_box, page_rotation, resolve, resolve_dict};
use super::geom::{display_to_user, user_rect_to_norm, Rect};

/// Stands in for a title that would repeat redacted text.
pub const REDACTED: &str = "Redacted";

const MAX_LEVEL: u32 = 32;
const MAX_ITEMS: usize = 20_000;

/// One bookmark. The list is in reading order; an entry belongs to the closest one before it
/// with a lower level.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Bookmark {
    #[serde(default)]
    pub level: u32,
    pub title: String,
    /// Page of the source, or of the output in an export job. None for a heading that only
    /// groups others.
    #[serde(default)]
    pub page: Option<u32>,
    /// Height on the displayed page (0 = top) to scroll to; None opens the page at its top.
    #[serde(default)]
    pub y: Option<f32>,
    /// Whether the entries below it are shown when the file is opened.
    #[serde(default)]
    pub open: bool,
}

/// The bookmarks of a document that lead to one of its pages, with the headings above them.
pub fn read(doc: &Document) -> Vec<Bookmark> {
    let Some(root) = doc.catalog().ok().and_then(|c| dict_get(doc, c, b"Outlines")).and_then(|o| o.as_dict().ok()) else { return vec![] };
    let mut reader = Reader { doc, pages: doc.get_pages().into_iter().map(|(n, id)| (id, n - 1)).collect(), named: None, seen: HashSet::new(), out: vec![] };
    reader.items(root, 0);
    select(&reader.out, |_| true)
}

struct Reader<'a> {
    doc: &'a Document,
    pages: BTreeMap<ObjectId, u32>,
    named: Option<BTreeMap<Vec<u8>, Object>>,
    seen: HashSet<ObjectId>,
    out: Vec<Bookmark>,
}

impl Reader<'_> {
    fn items(&mut self, parent: &Dictionary, level: u32) {
        let mut next = parent.get(b"First").ok().and_then(|o| o.as_reference().ok());
        while let Some(id) = next {
            // Broken files link items in circles.
            if self.out.len() >= MAX_ITEMS || !self.seen.insert(id) {
                return;
            }
            let Ok(item) = self.doc.get_dictionary(id) else { return };
            let (page, y) = self.target(item).map_or((None, None), |(p, y)| (Some(p), y));
            let open = dict_get(self.doc, item, b"Count").and_then(|c| c.as_i64().ok()).is_some_and(|c| c > 0);
            self.out.push(Bookmark { level, title: title(self.doc, item), page, y, open });
            if level + 1 < MAX_LEVEL {
                self.items(item, level + 1);
            }
            next = item.get(b"Next").ok().and_then(|o| o.as_reference().ok());
        }
    }

    fn target(&mut self, item: &Dictionary) -> Option<(u32, Option<f32>)> {
        let doc = self.doc;
        let dest = match dict_get(doc, item, b"Dest") {
            Some(d) => d,
            None => {
                let action = dict_get(doc, item, b"A")?.as_dict().ok()?;
                (get_name(doc, action, b"S")? == b"GoTo").then(|| dict_get(doc, action, b"D")).flatten()?
            }
        };
        let mut dest = dest.clone();
        if let Object::Name(n) | Object::String(n, _) = &dest {
            dest = self.named.get_or_insert_with(|| named(doc)).get(n)?.clone();
        }
        if let Ok(d) = dest.as_dict() {
            dest = dict_get(doc, d, b"D")?.clone();
        }
        let dest = dest.as_array().ok()?;
        let (id, page) = match dest.first()? {
            Object::Reference(id) => (*id, *self.pages.get(id)?),
            Object::Integer(n) => self.pages.iter().find(|(_, &p)| p as i64 == *n).map(|(&id, &p)| (id, p))?,
            _ => return None,
        };
        let number = |i: usize| dest.get(i).and_then(|o| resolve(doc, o).as_float().ok());
        let (x, top) = match dest.get(1).and_then(|o| resolve(doc, o).as_name().ok()) {
            Some(b"XYZ") => (number(2), number(3)),
            Some(b"FitH" | b"FitBH") => (None, number(2)),
            Some(b"FitR") => (number(2), number(5)),
            _ => (None, None),
        };
        let (bbox, rotation) = (page_box(doc, id), page_rotation(doc, id));
        // On a page turned sideways the height comes from the other coordinate.
        let point = match rotation {
            90 | 270 => x.map(|x| (x, bbox.y0)),
            _ => top.map(|y| (bbox.x0, y)),
        };
        let y = point.map(|(x, y)| user_rect_to_norm(&bbox, rotation, &Rect::new(x, y, x, y)).y.clamp(0.0, 1.0)).filter(|y| y.is_finite() && *y > 0.0);
        Some((page, y))
    }
}

fn title(doc: &Document, item: &Dictionary) -> String {
    let Some(o) = dict_get(doc, item, b"Title") else { return String::new() };
    let raw = o.as_str().unwrap_or_default();
    let text = match raw.strip_prefix(b"\xEF\xBB\xBF") {
        Some(utf8) => String::from_utf8_lossy(utf8).into_owned(),
        None => decode_text_string(o).unwrap_or_else(|_| raw.iter().map(|&b| b as char).collect()),
    };
    // Between two escapes stands a language code, not text.
    let text: String = text.split('\u{1b}').step_by(2).collect();
    clean(&text)
}

/// One line without control characters.
fn clean(title: &str) -> String {
    title.split(|c: char| c.is_whitespace() || c.is_control()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

/// Destinations by name, from the old dictionary and the newer name tree.
fn named(doc: &Document) -> BTreeMap<Vec<u8>, Object> {
    fn walk(doc: &Document, node: &Dictionary, depth: u8, out: &mut BTreeMap<Vec<u8>, Object>) {
        if let Some(names) = dict_get(doc, node, b"Names").and_then(|n| n.as_array().ok()) {
            for pair in names.chunks_exact(2) {
                if let Ok(name) = resolve(doc, &pair[0]).as_str() {
                    out.insert(name.to_vec(), resolve(doc, &pair[1]).clone());
                }
            }
        }
        for kid in dict_get(doc, node, b"Kids").and_then(|k| k.as_array().ok()).into_iter().flatten().filter(|_| depth < 12) {
            if let Some(kid) = resolve_dict(doc, kid) {
                walk(doc, kid, depth + 1, out);
            }
        }
    }
    let mut out = BTreeMap::new();
    let Ok(catalog) = doc.catalog() else { return out };
    if let Some(d) = dict_get(doc, catalog, b"Dests").and_then(|d| d.as_dict().ok()) {
        out.extend(d.iter().map(|(k, v)| (k.clone(), resolve(doc, v).clone())));
    }
    if let Some(tree) = dict_get(doc, catalog, b"Names").and_then(|n| n.as_dict().ok()).and_then(|n| dict_get(doc, n, b"Dests")).and_then(|d| d.as_dict().ok()) {
        walk(doc, tree, 0, &mut out);
    }
    out
}

/// The bookmarks whose page is kept. What was below a dropped one moves up in its place, and
/// headings with nothing left below them go.
pub fn select(list: &[Bookmark], keep: impl Fn(u32) -> bool) -> Vec<Bookmark> {
    let mut out: Vec<Bookmark> = Vec::new();
    let mut above: Vec<(u32, u32)> = Vec::new(); // level before and after, of the kept ancestors
    for b in list {
        above.retain(|a| a.0 < b.level);
        if b.page.is_none_or(&keep) {
            let level = above.last().map_or(0, |a| a.1 + 1);
            above.push((b.level, level));
            out.push(Bookmark { level, ..b.clone() });
        }
    }
    for i in (0..out.len()).rev() {
        if out[i].page.is_none() && out.get(i + 1).is_none_or(|n| n.level <= out[i].level) {
            out.remove(i);
        }
    }
    out
}

/// Gives the document these bookmarks. `page_of` finds the page behind a bookmark's number.
pub fn write<'a>(doc: &mut Document, list: &[Bookmark], page_of: impl Fn(u32) -> Option<&'a AssembledPage>) {
    let list = select(list, |p| page_of(p).is_some());
    if list.is_empty() {
        return;
    }
    let root = doc.new_object_id();
    let ids: Vec<ObjectId> = list.iter().map(|_| doc.new_object_id()).collect();
    let end = |i: usize| (i + 1..list.len()).find(|&k| list[k].level <= list[i].level).unwrap_or(list.len());
    let children = |i: usize| {
        let mut out = Vec::new();
        let mut k = i + 1;
        while k < end(i) {
            out.push(k);
            k = end(k);
        }
        out
    };
    // Entries shown below an item once it is unfolded.
    let mut shown = vec![0i64; list.len()];
    for i in (0..list.len()).rev() {
        shown[i] = children(i).into_iter().map(|c| 1 + if list[c].open { shown[c] } else { 0 }).sum();
    }
    let top: Vec<usize> = (0..list.len()).filter(|&i| list[i].level == 0).collect();
    let mut add = |parent: ObjectId, siblings: &[usize]| {
        for (n, &i) in siblings.iter().enumerate() {
            let b = &list[i];
            let title = clean(&b.title);
            let mut d = dictionary! { "Title" => text_string(if title.is_empty() { "Untitled" } else { &title }), "Parent" => parent };
            if n > 0 {
                d.set("Prev", ids[siblings[n - 1]]);
            }
            if let Some(&next) = siblings.get(n + 1) {
                d.set("Next", ids[next]);
            }
            if let (Some(first), Some(last)) = (children(i).first(), children(i).last()) {
                d.set("First", ids[*first]);
                d.set("Last", ids[*last]);
                d.set("Count", if b.open { shown[i] } else { -shown[i] });
            }
            if let Some(p) = b.page.and_then(&page_of) {
                let (x, y) = display_to_user(&p.bbox, p.total_rotation, 0.0, b.y.unwrap_or(0.0).clamp(0.0, 1.0));
                d.set("Dest", vec![p.page_id.into(), "XYZ".into(), x.into(), y.into(), Object::Null]);
            }
            doc.objects.insert(ids[i], Object::Dictionary(d));
        }
    };
    add(root, &top);
    (0..list.len()).for_each(|i| add(ids[i], &children(i)));
    let count: i64 = top.iter().map(|&i| 1 + if list[i].open { shown[i] } else { 0 }).sum();
    doc.objects.insert(root, dictionary! { "Type" => "Outlines", "First" => ids[top[0]], "Last" => ids[*top.last().unwrap()], "Count" => count }.into());
    if let Ok(catalog) = doc.catalog_mut() {
        catalog.set("Outlines", root);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::testutil::text_pdf;

    fn b(level: u32, title: &str, page: Option<u32>) -> Bookmark {
        Bookmark { level, title: title.into(), page, ..Default::default() }
    }

    fn brief(list: &[Bookmark]) -> Vec<(u32, &str, Option<u32>)> {
        list.iter().map(|b| (b.level, b.title.as_str(), b.page)).collect()
    }

    fn assembled(doc: &Document) -> Vec<AssembledPage> {
        doc.get_pages().into_values().map(|page_id| AssembledPage { page_id, bbox: page_box(doc, page_id), source_rotation: 0, total_rotation: page_rotation(doc, page_id) }).collect()
    }

    #[test]
    fn written_bookmarks_read_back_the_same() {
        let mut doc = text_pdf(&["a", "b", "c"]);
        let ids: Vec<_> = doc.get_pages().into_values().collect();
        doc.get_dictionary_mut(ids[1]).unwrap().set("Rotate", 90);
        let pages = assembled(&doc);
        let mut list = vec![b(0, "Eins – über Ж", Some(0)), b(1, "1.1", Some(1)), b(2, "1.1.1", Some(2)), b(1, "1.2", Some(0)), b(0, "Two", Some(2))];
        list[0].open = true;
        list[1].y = Some(0.25);
        list[4].y = Some(0.5);
        write(&mut doc, &list, |p| pages.get(p as usize));
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).unwrap();
        let back = Document::load_mem(&bytes).unwrap();
        let read = read(&back);
        assert_eq!(brief(&read), brief(&list));
        assert!(read[0].open && !read[1].open);
        let ys: Vec<_> = read.iter().map(|b| b.y.map(|y| (y * 100.0).round() as i32)).collect();
        assert_eq!(ys, [None, Some(25), None, None, Some(50)]);
        let root = back.catalog().unwrap().get(b"Outlines").and_then(|o| back.get_object(o.as_reference().unwrap())).unwrap().as_dict().unwrap();
        assert_eq!(root.get(b"Count").unwrap().as_i64().unwrap(), 4, "two on top and two in the open one");
    }

    #[test]
    fn children_of_dropped_bookmarks_move_up() {
        let list = [b(0, "A", Some(0)), b(1, "A.1", Some(1)), b(2, "A.1.1", Some(2)), b(1, "A.2", Some(0)), b(0, "group", None), b(1, "x", Some(1)), b(0, "end", Some(2))];
        assert_eq!(brief(&select(&list, |p| p == 2)), [(0, "A.1.1", Some(2)), (0, "end", Some(2))]);
        assert_eq!(brief(&select(&list, |p| p != 0)), [(0, "A.1", Some(1)), (1, "A.1.1", Some(2)), (0, "group", None), (1, "x", Some(1)), (0, "end", Some(2))]);
        assert!(select(&[b(0, "g", None), b(1, "g2", None)], |_| true).is_empty());
    }

    /// Named destinations, actions, odd title encodings and links in circles.
    #[test]
    fn reads_the_outlines_of_other_writers() {
        let mut doc = text_pdf(&["a", "b", "c"]);
        let p: Vec<_> = doc.get_pages().into_values().collect();
        let s = |b: &[u8]| Object::String(b.to_vec(), lopdf::StringFormat::Literal);
        let leaf = doc.add_object(dictionary! { "Names" => vec![s(b"two"), dictionary! { "D" => vec![p[1].into(), "FitH".into(), 396.into()] }.into()] });
        let ids: Vec<_> = (0..6).map(|_| doc.new_object_id()).collect();
        let web = dictionary! { "S" => "URI", "URI" => s(b"https://example.com") };
        let go = |d: Object| dictionary! { "S" => "GoTo", "D" => d };
        let items = [
            dictionary! { "Title" => s(b"\xFE\xFF\x00\x1b\x00d\x00e\x00\x1b\x00\xDC\x00b\x00e\x00r"), "Dest" => s(b"two"), "Next" => ids[1] },
            dictionary! { "Title" => s(b"\xEF\xBB\xBFGr\xC3\xB6\xC3\x9Fe\r\n"), "A" => go("old".into()), "Next" => ids[2] },
            dictionary! { "Title" => s(b"web"), "A" => web.clone(), "Next" => ids[3] },
            dictionary! { "Title" => s(b"group"), "A" => web, "First" => ids[4], "Count" => 1, "Next" => ids[5] },
            dictionary! { "Title" => s(b"in it"), "Dest" => vec![2.into(), "Fit".into()] },
            dictionary! { "Title" => s(b"gone"), "Dest" => vec![Object::Reference((999, 0)), "Fit".into()], "Next" => ids[0] },
        ];
        ids.iter().zip(items).for_each(|(&id, d)| drop(doc.objects.insert(id, d.into())));
        let root = doc.add_object(dictionary! { "First" => ids[0] });
        let c = doc.catalog_mut().unwrap();
        c.set("Outlines", root);
        c.set("Names", dictionary! { "Dests" => dictionary! { "Kids" => vec![leaf.into()] } });
        c.set("Dests", dictionary! { "old" => vec![p[0].into(), "XYZ".into(), Object::Null, Object::Null, Object::Null] });
        let list = read(&doc);
        assert_eq!(brief(&list), [(0, "Über", Some(1)), (0, "Größe", Some(0)), (0, "group", None), (1, "in it", Some(2))]);
        assert_eq!((list[0].y, list[1].y, list[2].open), (Some(0.5), None, true));
    }
}
