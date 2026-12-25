//! Small `lopdf` helpers: object resolution, inherited page attributes and content streams.

use lopdf::{content::{Content, Operation}, Dictionary, Document, Object, ObjectId, Stream};

use super::geom::{norm_rotation, Rect};

/// Follows indirect references (bounded, to survive reference cycles).
pub fn resolve<'a>(doc: &'a Document, mut obj: &'a Object) -> &'a Object {
    for _ in 0..16 {
        match obj {
            Object::Reference(id) => match doc.get_object(*id) {
                Ok(o) => obj = o,
                Err(_) => return &Object::Null,
            },
            _ => return obj,
        }
    }
    &Object::Null
}

/// A dictionary, or the dictionary of a stream, behind `obj`.
pub fn resolve_dict<'a>(doc: &'a Document, obj: &'a Object) -> Option<&'a Dictionary> {
    match resolve(doc, obj) {
        Object::Dictionary(d) => Some(d),
        Object::Stream(s) => Some(&s.dict),
        _ => None,
    }
}

pub fn dict_get<'a>(doc: &'a Document, dict: &'a Dictionary, key: &[u8]) -> Option<&'a Object> {
    dict.get(key).ok().map(|o| resolve(doc, o)).filter(|o| !matches!(o, Object::Null))
}

pub fn get_num(doc: &Document, dict: &Dictionary, key: &[u8]) -> Option<f32> {
    dict_get(doc, dict, key)?.as_float().ok()
}

pub fn get_name<'a>(doc: &'a Document, dict: &'a Dictionary, key: &[u8]) -> Option<&'a [u8]> {
    dict_get(doc, dict, key)?.as_name().ok()
}

pub fn obj_to_rect(doc: &Document, obj: &Object) -> Option<Rect> {
    let arr = resolve(doc, obj).as_array().ok()?;
    if arr.len() != 4 {
        return None;
    }
    let v: Vec<f32> = arr.iter().map(|o| resolve(doc, o).as_float().ok()).collect::<Option<_>>()?;
    Some(Rect::new(v[0], v[1], v[2], v[3]))
}

pub fn rect_to_obj(r: &Rect) -> Object {
    Object::Array(vec![r.x0.into(), r.y0.into(), r.x1.into(), r.y1.into()])
}

/// Looks up `key` on the page or, failing that, its `/Parent` chain (inheritable attributes).
pub fn inherited(doc: &Document, page_id: ObjectId, key: &[u8]) -> Option<Object> {
    let mut node = doc.get_dictionary(page_id).ok()?;
    for _ in 0..64 {
        if let Ok(v) = node.get(key) {
            return Some(v.clone());
        }
        let parent = node.get(b"Parent").ok()?.as_reference().ok()?;
        node = doc.get_dictionary(parent).ok()?;
    }
    None
}

/// The visible page box: `/CropBox` clipped to `/MediaBox`, defaulting to US Letter.
pub fn page_box(doc: &Document, page_id: ObjectId) -> Rect {
    let media = inherited(doc, page_id, b"MediaBox")
        .and_then(|o| obj_to_rect(doc, &o))
        .unwrap_or(Rect::new(0.0, 0.0, 612.0, 792.0));
    inherited(doc, page_id, b"CropBox")
        .and_then(|o| obj_to_rect(doc, &o))
        .and_then(|c| c.intersection(&media))
        .filter(|r| r.area() > 0.0)
        .unwrap_or(media)
}

pub fn page_rotation(doc: &Document, page_id: ObjectId) -> i32 {
    inherited(doc, page_id, b"Rotate")
        .and_then(|o| resolve(doc, &o).as_i64().ok())
        .map(norm_rotation)
        .unwrap_or(0)
}

/// The page's (possibly inherited) resource dictionary, cloned and dereferenced.
pub fn page_resources(doc: &Document, page_id: ObjectId) -> Dictionary {
    inherited(doc, page_id, b"Resources")
        .and_then(|o| resolve_dict(doc, &o).cloned())
        .unwrap_or_default()
}

/// Decodes all content streams of a page into operations.
pub fn page_operations(doc: &Document, page_id: ObjectId) -> lopdf::Result<Content> {
    let data = doc.get_page_content(page_id);
    Content::decode(&data)
}

pub fn new_content_stream(data: Vec<u8>) -> Stream {
    let mut s = Stream::new(Dictionary::new(), data);
    let _ = s.compress();
    s
}

/// Replaces the page's content with a single fresh stream (shared streams stay untouched).
pub fn set_page_content(doc: &mut Document, page_id: ObjectId, data: Vec<u8>) -> lopdf::Result<()> {
    let id = doc.add_object(new_content_stream(data));
    doc.get_dictionary_mut(page_id)?.set("Contents", Object::Reference(id));
    Ok(())
}

/// How many `q` a content stream leaves open and how many `Q` it has too many. Both occur in
/// real files and would let the page's own scaling leak into what is appended.
pub fn unbalanced(ops: &[Operation]) -> (usize, usize) {
    let (mut open, mut extra) = (0, 0);
    for op in ops {
        match op.operator.as_str() {
            "q" => open += 1,
            "Q" if open > 0 => open -= 1,
            "Q" => extra += 1,
            _ => {}
        }
    }
    (open, extra)
}

/// Wraps the existing content in `q … Q` and appends `suffix`, which therefore runs with the
/// page's default graphics state no matter what the original content left behind.
pub fn wrap_and_append(doc: &mut Document, page_id: ObjectId, suffix: Vec<u8>) -> lopdf::Result<()> {
    let existing: Vec<Object> = match doc.get_dictionary(page_id)?.get(b"Contents") {
        Ok(Object::Reference(id)) => vec![Object::Reference(*id)],
        Ok(Object::Array(arr)) => arr.clone(),
        _ => vec![],
    };
    let (open, extra) = page_operations(doc, page_id).map(|c| unbalanced(&c.operations)).unwrap_or_default();
    let head = doc.add_object(new_content_stream(b"q\n".repeat(1 + extra)));
    let mut tail_data = b"\n".to_vec();
    tail_data.extend(b"Q\n".repeat(1 + open));
    tail_data.extend_from_slice(&suffix);
    let tail = doc.add_object(new_content_stream(tail_data));
    let mut contents = vec![Object::Reference(head)];
    contents.extend(existing);
    contents.push(Object::Reference(tail));
    doc.get_dictionary_mut(page_id)?.set("Contents", Object::Array(contents));
    Ok(())
}

/// Resolves `/Resources /XObject /<name>` to an object id.
pub fn xobject_id(doc: &Document, resources: &Dictionary, name: &[u8]) -> Option<ObjectId> {
    let xobjects = dict_get(doc, resources, b"XObject").and_then(|o| o.as_dict().ok())?;
    xobjects.get(name).ok()?.as_reference().ok()
}

/// Adds `name -> id` under `/XObject` in a (direct) resource dictionary.
pub fn add_xobject(doc: &Document, resources: &mut Dictionary, name: &[u8], id: ObjectId) {
    let mut xobjects = dict_get(doc, resources, b"XObject")
        .and_then(|o| o.as_dict().ok())
        .cloned()
        .unwrap_or_default();
    xobjects.set(name.to_vec(), Object::Reference(id));
    resources.set("XObject", Object::Dictionary(xobjects));
}

/// Adds `name -> id` under `/Font` in a (direct) resource dictionary.
pub fn add_font(doc: &Document, resources: &mut Dictionary, name: &[u8], id: ObjectId) {
    let mut fonts = dict_get(doc, resources, b"Font")
        .and_then(|o| o.as_dict().ok())
        .cloned()
        .unwrap_or_default();
    fonts.set(name.to_vec(), Object::Reference(id));
    resources.set("Font", Object::Dictionary(fonts));
}

/// Number of glyph-showing operators in a page's content (a text-layer heuristic used
/// when pdfium is unavailable).
pub fn count_text_ops(doc: &Document, page_id: ObjectId) -> usize {
    page_operations(doc, page_id)
        .map(|c| c.operations.iter().filter(|op| matches!(op.operator.as_str(), "Tj" | "TJ" | "'" | "\"")).count())
        .unwrap_or(0)
}
