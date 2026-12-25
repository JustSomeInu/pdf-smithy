//! PDF form fields: listing them for the UI, filling them with matching appearances, and
//! carrying them through assembly as a working form or as flat page content.
//!
//! The assembler gives the output a new catalog, so the form tree is rebuilt from the fields
//! on the pages that made it into the output. Nothing of the old tree is kept: it would
//! reference the values and pages of everything the user left out.

use std::collections::{HashMap, HashSet};

use lopdf::{decode_text_string, dictionary, text_string, Dictionary, Document, Object, ObjectId, Stream, StringFormat};
use serde::{Deserialize, Serialize};

use super::content::{self, dict_get, get_name, get_num, resolve, resolve_dict};
use super::geom::{norm_rotation, user_rect_to_norm, Matrix, NormRect, Rect};
use super::textfont::{self, font};

/// New values by field key. A text field has one value, a check box or radio group the state
/// that is on (or none), a list the chosen options.
pub type Values = HashMap<String, Vec<String>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FieldKind {
    Text,
    Checkbox,
    Radio,
    Combo,
    List,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FieldOption {
    pub value: String,
    pub label: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FieldWidget {
    pub page_index: u32,
    /// Place on the source page as displayed.
    pub rect: NormRect,
    /// Clockwise turn of its content on that page.
    pub turn: i32,
    /// The state this check box or radio button stands for.
    pub state: Option<String>,
    /// Font size in points, 0 for automatic.
    pub size_pt: f32,
}

/// One field; same-named fields are one, as in every viewer.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FormField {
    pub key: String,
    pub label: String,
    pub kind: FieldKind,
    pub values: Vec<String>,
    pub options: Vec<FieldOption>,
    pub multiline: bool,
    /// The user may type something that is not in the list.
    pub editable: bool,
    pub multiple: bool,
    /// One character per cell, as many as `max_len`.
    pub comb: bool,
    pub max_len: Option<u32>,
    pub read_only: bool,
    pub widgets: Vec<FieldWidget>,
}

const READ_ONLY: i64 = 1;
const MULTILINE: i64 = 1 << 12;
const PASSWORD: i64 = 1 << 13;
const RADIO: i64 = 1 << 15;
const PUSH_BUTTON: i64 = 1 << 16;
const COMBO: i64 = 1 << 17;
const EDITABLE: i64 = 1 << 18;
const FILE_SELECT: i64 = 1 << 20;
const MULTI_SELECT: i64 = 1 << 21;
const COMB: i64 = 1 << 24;

/// Annotation flags that keep a widget off the screen.
const HIDDEN: i64 = 1 << 1 | 1 << 5;
const PRINT: i64 = 1 << 2;

/// Keys that belong to the field, as opposed to its widgets.
const FIELD_KEYS: [&[u8]; 17] = [b"FT", b"Ff", b"V", b"DV", b"DA", b"Q", b"MaxLen", b"Opt", b"I", b"TI", b"T", b"TU", b"TM", b"Parent", b"Kids", b"RV", b"DS"];

/// A field attribute, looked up through the parents.
fn attr(doc: &Document, id: ObjectId, key: &[u8]) -> Option<Object> {
    let mut node = doc.get_dictionary(id).ok()?;
    for _ in 0..32 {
        if let Some(v) = dict_get(doc, node, key) {
            return Some(v.clone());
        }
        node = dict_get(doc, node, b"Parent")?.as_dict().ok()?;
    }
    None
}

fn string(doc: &Document, o: &Object) -> Option<String> {
    match resolve(doc, o) {
        Object::Name(n) => Some(name_text(n)),
        // Long values may be stored as streams.
        Object::Stream(s) => decode_text_string(&Object::String(s.decompressed_content().unwrap_or_else(|_| s.content.clone()), StringFormat::Literal)).ok(),
        o => decode_text_string(o).ok(),
    }
}

/// Names are bytes; states such as `/M#e4nnlich` are Latin-1 in practice.
fn name_text(n: &[u8]) -> String {
    std::str::from_utf8(n).map(String::from).unwrap_or_else(|_| n.iter().map(|&b| b as char).collect())
}

/// The object that holds a widget's field: itself, or its parent when it has no own name.
fn field_of(doc: &Document, widget: ObjectId) -> ObjectId {
    let Ok(d) = doc.get_dictionary(widget) else { return widget };
    match d.get(b"Parent").and_then(|p| p.as_reference()) {
        Ok(parent) if !d.has(b"T") && doc.get_dictionary(parent).is_ok() => parent,
        _ => widget,
    }
}

/// Partial names from the root down.
fn path(doc: &Document, field: ObjectId) -> Vec<String> {
    let mut out = Vec::new();
    let mut node = doc.get_dictionary(field).ok();
    for _ in 0..32 {
        let Some(d) = node else { break };
        if let Some(t) = d.get(b"T").ok().and_then(|t| string(doc, t)) {
            out.push(t);
        }
        node = dict_get(doc, d, b"Parent").and_then(|p| p.as_dict().ok());
    }
    out.reverse();
    out
}

fn annotations(doc: &Document, page: ObjectId) -> Vec<Object> {
    doc.get_dictionary(page).ok().and_then(|d| dict_get(doc, d, b"Annots")).and_then(|a| a.as_array().ok()).cloned().unwrap_or_default()
}

fn widgets(doc: &Document, page: ObjectId) -> Vec<ObjectId> {
    annotations(doc, page)
        .iter()
        .filter_map(|a| a.as_reference().ok())
        .filter(|&id| doc.get_dictionary(id).is_ok_and(|d| get_name(doc, d, b"Subtype") == Some(b"Widget")))
        .collect()
}

fn flags(doc: &Document, d: &Dictionary) -> i64 {
    dict_get(doc, d, b"F").and_then(|f| f.as_i64().ok()).unwrap_or(0)
}

/// The appearance states of a button other than `Off`.
fn on_state(doc: &Document, widget: &Dictionary) -> Option<Vec<u8>> {
    let normal = dict_get(doc, dict_get(doc, widget, b"AP")?.as_dict().ok()?, b"N")?;
    let Object::Dictionary(states) = normal else { return None };
    states.iter().map(|(k, _)| k).find(|k| k.as_slice() != b"Off").cloned()
}

fn field_flags(doc: &Document, field: ObjectId) -> i64 {
    attr(doc, field, b"Ff").and_then(|f| f.as_i64().ok()).unwrap_or(0)
}

/// None for fields that cannot be filled here: push buttons, signatures, passwords, files.
fn kind(doc: &Document, field: ObjectId) -> Option<FieldKind> {
    let ff = field_flags(doc, field);
    match attr(doc, field, b"FT")?.as_name().ok()? {
        b"Tx" if ff & (PASSWORD | FILE_SELECT) == 0 => Some(FieldKind::Text),
        b"Btn" if ff & PUSH_BUTTON != 0 => None,
        b"Btn" => Some(if ff & RADIO != 0 { FieldKind::Radio } else { FieldKind::Checkbox }),
        b"Ch" => Some(if ff & COMBO != 0 { FieldKind::Combo } else { FieldKind::List }),
        _ => None,
    }
}

fn options(doc: &Document, field: ObjectId) -> Vec<FieldOption> {
    let Some(Object::Array(items)) = attr(doc, field, b"Opt") else { return vec![] };
    items
        .iter()
        .filter_map(|o| match resolve(doc, o) {
            Object::Array(pair) => Some(FieldOption { value: string(doc, pair.first()?)?, label: string(doc, pair.get(1)?)? }),
            o => string(doc, o).map(|s| FieldOption { value: s.clone(), label: s }),
        })
        .collect()
}

fn choices(doc: &Document, field: ObjectId) -> Vec<String> {
    match attr(doc, field, b"V") {
        Some(Object::Array(a)) => a.iter().filter_map(|o| string(doc, o)).collect(),
        Some(v) => string(doc, &v).into_iter().filter(|s| !s.is_empty()).collect(),
        None => vec![],
    }
}

/// Text appearance settings from a `/DA` string.
struct TextStyle {
    size: f32,
    color: String,
}

fn text_style(doc: &Document, widget: ObjectId, default: Option<&Object>) -> TextStyle {
    let da = attr(doc, widget, b"DA").or_else(|| default.cloned()).and_then(|o| o.as_str().ok().map(|s| String::from_utf8_lossy(s).to_string())).unwrap_or_default();
    let tokens: Vec<&str> = da.split_whitespace().collect();
    let mut style = TextStyle { size: 0.0, color: "0 g".into() };
    for (i, t) in tokens.iter().enumerate() {
        let operands = |n: usize| i.checked_sub(n).map(|from| &tokens[from..i]).filter(|o| o.iter().all(|v| v.parse::<f32>().is_ok()));
        match *t {
            "Tf" => style.size = operands(1).and_then(|o| o[0].parse::<f32>().ok()).unwrap_or(0.0).abs(),
            "g" | "rg" | "k" => {
                if let Some(o) = operands(match *t { "g" => 1, "rg" => 3, _ => 4 }) {
                    style.color = format!("{} {t}", o.join(" "));
                }
            }
            _ => {}
        }
    }
    style
}

pub(super) fn acro_form(doc: &Document) -> Option<Dictionary> {
    dict_get(doc, doc.catalog().ok()?, b"AcroForm")?.as_dict().ok().cloned()
}

/// The widgets of every page with their field, in page order.
fn all_widgets(doc: &Document) -> Vec<(u32, ObjectId, ObjectId, ObjectId)> {
    doc.get_pages().iter().flat_map(|(n, &page)| widgets(doc, page).into_iter().map(move |w| (n - 1, page, w, field_of(doc, w)))).collect()
}

fn field_key(doc: &Document, field: ObjectId) -> String {
    let name = path(doc, field).join(".");
    if name.is_empty() { format!("#{}", field.0) } else { name }
}

/// Lists the fields that can be filled, in page order.
pub fn list(doc: &Document) -> Vec<FormField> {
    let default = acro_form(doc).and_then(|a| dict_get(doc, &a, b"DA").cloned());
    let mut out: Vec<FormField> = Vec::new();
    let mut index: HashMap<(String, FieldKind), usize> = HashMap::new();
    for (page_index, page, id, field) in all_widgets(doc) {
        let (Some(kind), Ok(d)) = (kind(doc, field), doc.get_dictionary(id)) else { continue };
        let Some(rect) = d.get(b"Rect").ok().and_then(|r| content::obj_to_rect(doc, r)).filter(|r| r.area() > 0.0) else { continue };
        if flags(doc, d) & HIDDEN != 0 {
            continue;
        }
        let key = field_key(doc, field);
        let ff = field_flags(doc, field);
        let at = *index.entry((key.clone(), kind)).or_insert_with(|| {
            let label = attr(doc, field, b"TU").and_then(|t| string(doc, &t)).filter(|t| !t.trim().is_empty());
            out.push(FormField {
                label: label.unwrap_or_else(|| path(doc, field).pop().unwrap_or_else(|| "Field".into())),
                key,
                kind,
                values: match kind {
                    FieldKind::Text => attr(doc, field, b"V").and_then(|v| string(doc, &v)).filter(|s| !s.is_empty()).into_iter().collect(),
                    FieldKind::Combo | FieldKind::List => choices(doc, field),
                    _ => vec![],
                },
                options: if matches!(kind, FieldKind::Combo | FieldKind::List) { options(doc, field) } else { vec![] },
                multiline: kind == FieldKind::Text && ff & MULTILINE != 0,
                editable: kind == FieldKind::Combo && ff & EDITABLE != 0,
                multiple: kind == FieldKind::List && ff & MULTI_SELECT != 0,
                comb: false,
                max_len: if kind == FieldKind::Text { attr(doc, field, b"MaxLen").and_then(|m| m.as_i64().ok()).and_then(|m| u32::try_from(m).ok()).filter(|&m| m > 0) } else { None },
                read_only: ff & READ_ONLY != 0,
                widgets: vec![],
            });
            out.len() - 1
        });
        let f = &mut out[at];
        f.comb = f.max_len.is_some() && !f.multiline && ff & COMB != 0;
        let state = matches!(kind, FieldKind::Checkbox | FieldKind::Radio).then(|| on_state(doc, d).map_or("Yes".into(), |s| name_text(&s)));
        if let Some(s) = state.as_ref().filter(|_| get_name(doc, d, b"AS").is_some_and(|a| a != b"Off")) {
            if f.values.is_empty() && get_name(doc, d, b"AS").map(name_text).as_ref() == Some(s) {
                f.values.push(s.clone());
            }
        }
        let rotation = content::page_rotation(doc, page);
        let own = widget_rotation(doc, d);
        f.widgets.push(FieldWidget {
            page_index,
            rect: user_rect_to_norm(&content::page_box(doc, page), rotation, &rect),
            turn: norm_rotation((rotation - own) as i64),
            state,
            size_pt: text_style(doc, id, default.as_ref()).size,
        });
    }
    out
}

fn widget_rotation(doc: &Document, widget: &Dictionary) -> i32 {
    let mk = dict_get(doc, widget, b"MK").and_then(|m| m.as_dict().ok());
    norm_rotation(mk.and_then(|m| get_num(doc, m, b"R")).unwrap_or(0.0) as i64)
}

/// The fields among `values` that change, with the characters that could not be printed.
pub fn unprintable(doc: &Document, values: &Values) -> Vec<(String, String)> {
    list(doc)
        .iter()
        .filter(|f| matches!(f.kind, FieldKind::Text | FieldKind::Combo | FieldKind::List))
        .filter_map(|f| {
            let shown: String = values.get(&f.key).filter(|v| **v != f.values)?.iter().map(|v| label_of(&f.options, v)).collect();
            let bad = font().unsupported(&shown);
            (!bad.is_empty()).then(|| (f.label.clone(), bad))
        })
        .collect()
}

fn label_of<'a>(options: &'a [FieldOption], value: &'a str) -> &'a str {
    options.iter().find(|o| o.value == value).map_or(value, |o| &o.label)
}

/// Whether the document has fields on its pages.
pub fn has_form(doc: &Document) -> bool {
    !all_widgets(doc).is_empty()
}

/// Source page and place of every widget whose value `values` changes.
pub fn changed_places(doc: &Document, values: &Values) -> Vec<(u32, NormRect)> {
    list(doc)
        .iter()
        .filter(|f| !f.read_only && values.get(&f.key).is_some_and(|v| *v != f.values))
        .flat_map(|f| f.widgets.iter().map(|w| (w.page_index, w.rect)))
        .collect()
}

/// Writes `values` into a source document and draws their appearances. Fields that have a
/// value but no (or, by the form's own word, an outdated) appearance get one too, because
/// that is what viewers did before the form was taken apart. Returns warnings.
pub fn fill(doc: &mut Document, values: &Values) -> Vec<String> {
    let form = acro_form(doc);
    let default = form.as_ref().and_then(|a| dict_get(doc, a, b"DA").cloned());
    let outdated = form.as_ref().and_then(|a| dict_get(doc, a, b"NeedAppearances")).and_then(|n| n.as_bool().ok()).unwrap_or(false);
    let current: HashMap<String, FormField> = list(doc).into_iter().map(|f| (f.key.clone(), f)).collect();
    let mut warnings = Vec::new();
    let mut embedded = None;
    for (_, _, id, field) in all_widgets(doc) {
        let Some(kind) = kind(doc, field) else { continue };
        let key = field_key(doc, field);
        let new = values.get(&key).filter(|v| current.get(&key).is_some_and(|f| f.kind == kind && !f.read_only && f.values != **v));
        if matches!(kind, FieldKind::Checkbox | FieldKind::Radio) {
            if let Some(v) = new {
                set_button(doc, id, field, v.first().map(String::as_str));
            }
            continue;
        }
        let options = options(doc, field);
        if let Some(v) = new {
            set_value(doc, id, field, kind, v, &options);
        }
        let value = match kind {
            FieldKind::Text => attr(doc, field, b"V").and_then(|v| string(doc, &v)).into_iter().collect(),
            _ => choices(doc, field),
        };
        let drawn = doc.get_dictionary(id).ok().and_then(|d| dict_get(doc, d, b"AP")).and_then(|a| a.as_dict().ok()).and_then(|a| dict_get(doc, a, b"N")).is_some();
        let has_value = value.iter().any(|v| !v.is_empty());
        if new.is_none() && (!has_value || (drawn && !outdated)) {
            continue;
        }
        let shown: Vec<String> = value.iter().map(|v| label_of(&options, v).to_string()).collect();
        if new.is_none() && !font().unsupported(&shown.concat()).is_empty() {
            continue;
        }
        let font_id = *embedded.get_or_insert_with(|| textfont::embed(doc));
        let style = text_style(doc, id, default.as_ref());
        if draw(doc, id, field, kind, &shown, &options, style, font_id) == Some(false) && new.is_some() {
            let label = current.get(&key).map_or(key.as_str(), |f| &f.label);
            warnings.push(format!("The text in field “{label}” is longer than the field and is cut off"));
        }
    }
    warnings
}

fn set_value(doc: &mut Document, widget: ObjectId, field: ObjectId, kind: FieldKind, values: &[String], options: &[FieldOption]) {
    let v = match (kind, values) {
        (FieldKind::List, [_, _, ..]) => Object::Array(values.iter().map(|s| text_string(s)).collect()),
        (_, values) => text_string(values.first().map_or("", String::as_str)),
    };
    if widget != field {
        if let Ok(d) = doc.get_dictionary_mut(widget) {
            d.remove(b"V");
        }
    }
    let Ok(d) = doc.get_dictionary_mut(field) else { return };
    d.set("V", v);
    // Older copies of the value: formatted text and selected positions.
    for k in [&b"RV"[..], b"DS", b"I", b"TI"] {
        d.remove(k);
    }
    if kind == FieldKind::List {
        let mut at: Vec<i64> = values.iter().filter_map(|v| options.iter().position(|o| &o.value == v)).map(|i| i as i64).collect();
        at.sort_unstable();
        d.set("I", at.into_iter().map(Object::Integer).collect::<Vec<_>>());
    }
}

fn set_button(doc: &mut Document, widget: ObjectId, field: ObjectId, on: Option<&str>) {
    let Ok(d) = doc.get_dictionary(widget) else { return };
    let state = on_state(doc, d).unwrap_or_else(|| {
        // No appearance to switch to: draw a plain one.
        draw_button(doc, widget);
        b"Yes".to_vec()
    });
    let is_on = on == Some(name_text(&state).as_str());
    let state_name = if is_on { state.clone() } else { b"Off".to_vec() };
    if let Ok(d) = doc.get_dictionary_mut(widget) {
        d.set("AS", Object::Name(state_name));
        if widget != field {
            d.remove(b"V");
        }
    }
    let Ok(d) = doc.get_dictionary_mut(field) else { return };
    if is_on {
        d.set("V", Object::Name(state));
    } else if on.is_none() || widget == field {
        d.set("V", Object::Name(b"Off".to_vec()));
    }
}

fn draw_button(doc: &mut Document, widget: ObjectId) {
    let Some(b) = WidgetBox::read(doc, widget) else { return };
    let (w, h, frame) = (b.w, b.h, b.frame.clone());
    let s = w.min(h);
    let (x, y) = ((w - s) / 2.0, (h - s) / 2.0);
    let p = |u: f32, v: f32| format!("{:.3} {:.3}", x + u * s, y + v * s);
    let tick = format!("{frame}q 0 G 1 J 1 j {:.3} w {} m {} l {} l S Q\n", 0.11 * s, p(0.2, 0.48), p(0.42, 0.24), p(0.8, 0.76));
    let on = b.stream(doc, tick, Dictionary::new());
    let off = b.stream(doc, frame, Dictionary::new());
    if let Ok(d) = doc.get_dictionary_mut(widget) {
        d.set("AP", dictionary! { "N" => dictionary! { "Yes" => on, "Off" => off } });
    }
}

/// A widget's upright box plus its background and border.
struct WidgetBox {
    w: f32,
    h: f32,
    border: f32,
    matrix: [f32; 6],
    frame: String,
}

fn color(doc: &Document, mk: &Dictionary, key: &[u8], operators: [&str; 3]) -> Option<String> {
    let c: Vec<f32> = dict_get(doc, mk, key)?.as_array().ok()?.iter().filter_map(|v| resolve(doc, v).as_float().ok()).collect();
    let op = match c.len() {
        1 => operators[0],
        3 => operators[1],
        4 => operators[2],
        _ => return None,
    };
    Some(format!("{} {op}\n", c.iter().map(|v| format!("{v:.3}")).collect::<Vec<_>>().join(" ")))
}

impl WidgetBox {
    fn read(doc: &Document, widget: ObjectId) -> Option<Self> {
        let d = doc.get_dictionary(widget).ok()?;
        let r = content::obj_to_rect(doc, d.get(b"Rect").ok()?).filter(|r| r.area() > 0.0)?;
        let (rw, rh) = (r.width(), r.height());
        // The appearance is drawn upright and turned into the rectangle by its matrix.
        let (w, h, matrix) = match widget_rotation(doc, d) {
            90 => (rh, rw, [0.0, 1.0, -1.0, 0.0, rw, 0.0]),
            180 => (rw, rh, [-1.0, 0.0, 0.0, -1.0, rw, rh]),
            270 => (rh, rw, [0.0, -1.0, 1.0, 0.0, 0.0, rh]),
            _ => (rw, rh, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]),
        };
        let bs = dict_get(doc, d, b"BS").and_then(|b| b.as_dict().ok());
        let legacy = dict_get(doc, d, b"Border").and_then(|b| b.as_array().ok()).and_then(|b| resolve(doc, b.get(2)?).as_float().ok());
        let border = bs.and_then(|b| get_num(doc, b, b"W")).or(legacy).unwrap_or(1.0).clamp(0.0, w.min(h) / 4.0);
        let mut frame = String::new();
        if let Some(mk) = dict_get(doc, d, b"MK").and_then(|m| m.as_dict().ok()) {
            if let Some(c) = color(doc, mk, b"BG", ["g", "rg", "k"]) {
                frame.push_str(&format!("q {c}0 0 {w:.3} {h:.3} re f Q\n"));
            }
            if let Some(c) = color(doc, mk, b"BC", ["G", "RG", "K"]).filter(|_| border > 0.0) {
                let half = border / 2.0;
                let line = match bs.and_then(|b| get_name(doc, b, b"S")) {
                    Some(b"U") => format!("0 {half:.3} m {w:.3} {half:.3} l S"),
                    style => {
                        let dash = if style == Some(b"D") { "[3 3] 0 d " } else { "" };
                        format!("{dash}{half:.3} {half:.3} {:.3} {:.3} re S", w - border, h - border)
                    }
                };
                frame.push_str(&format!("q {c}{border:.3} w {line} Q\n"));
            }
        }
        Some(WidgetBox { w, h, border, matrix, frame })
    }

    fn stream(&self, doc: &mut Document, ops: String, resources: Dictionary) -> ObjectId {
        let dict = dictionary! {
            "Type" => "XObject", "Subtype" => "Form",
            "BBox" => vec![0.into(), 0.into(), self.w.into(), self.h.into()],
            "Matrix" => self.matrix.iter().map(|&v| v.into()).collect::<Vec<Object>>(),
            "Resources" => resources,
        };
        let mut s = Stream::new(dict, ops.into_bytes());
        let _ = s.compress();
        doc.add_object(s)
    }
}

fn hex(s: &str) -> String {
    s.chars().filter_map(|c| font().glyph(c)).map(|(g, _)| format!("{g:04X}")).collect()
}

/// Breaks text into lines no wider than `width` em.
fn wrap(text: &str, width: f32) -> Vec<String> {
    let mut out = Vec::new();
    for paragraph in text.split('\n') {
        let mut line = String::new();
        for word in paragraph.split_inclusive(' ') {
            if !line.is_empty() && font().width(&line) + font().width(word.trim_end()) > width {
                out.push(std::mem::take(&mut line));
            }
            for c in word.chars() {
                // A word longer than a line breaks where it has to.
                if c != ' ' && !line.is_empty() && font().width(&line) + font().glyph(c).map_or(0.0, |g| g.1) > width {
                    out.push(std::mem::take(&mut line));
                }
                line.push(c);
            }
        }
        out.push(line);
    }
    out
}

/// Draws a text or choice field. Returns whether everything fits.
#[allow(clippy::too_many_arguments)]
fn draw(doc: &mut Document, widget: ObjectId, field: ObjectId, kind: FieldKind, shown: &[String], options: &[FieldOption], style: TextStyle, font_id: ObjectId) -> Option<bool> {
    let b = WidgetBox::read(doc, widget)?;
    let ff = field_flags(doc, field);
    let int = |key: &[u8]| attr(doc, field, key).and_then(|v| v.as_i64().ok());
    let quadding = attr(doc, widget, b"Q").and_then(|q| q.as_i64().ok()).unwrap_or(0);
    let line_em = font().ascent + font().descent;
    let pad = (b.border * 2.0).max(2.0).min(b.w / 4.0);
    let inner_w = b.w - 2.0 * pad;
    let text = shown.first().map(|s| s.replace("\r\n", "\n").replace('\r', "\n")).unwrap_or_default();
    let at = |line: &str, size: f32| match quadding {
        1 => (b.w - font().width(line) * size) / 2.0,
        2 => b.w - pad - font().width(line) * size,
        _ => pad,
    };
    let mut ops = b.frame.clone();
    let clip = b.border.min(b.h / 4.0);
    ops.push_str(&format!("/Tx BMC\nq {clip:.3} {clip:.3} {:.3} {:.3} re W n\n", b.w - 2.0 * clip, b.h - 2.0 * clip));
    let mut lines: Vec<(f32, f32, String)> = Vec::new();
    let (size, fits);
    if kind == FieldKind::List {
        size = if style.size > 0.0 { style.size } else { 12.0 };
        let row = line_em * size;
        let rows = ((b.h - 2.0 * clip) / row).floor().max(1.0) as usize;
        let chosen = |o: &FieldOption| shown.contains(&o.label);
        // Scrolled so the first chosen option is in view.
        let first = options.iter().position(chosen).filter(|&i| i >= rows).unwrap_or(0).min(options.len().saturating_sub(rows));
        for (i, o) in options.iter().skip(first).enumerate() {
            let top = b.h - clip - i as f32 * row;
            if top <= 0.0 {
                break;
            }
            if chosen(o) {
                ops.push_str(&format!("q 0.6 0.757 0.855 rg {clip:.3} {:.3} {:.3} {row:.3} re f Q\n", top - row, b.w - 2.0 * clip));
            }
            lines.push((at(&o.label, size), top - font().ascent * size, o.label.clone()));
        }
        fits = true;
    } else if kind == FieldKind::Text && ff & MULTILINE != 0 {
        let room = b.h - 2.0 * pad;
        let fit = |s: f32| wrap(&text, inner_w / s).len() as f32 * line_em * s <= room + 0.5;
        size = if style.size > 0.0 { style.size } else { (0..=16).map(|i| 12.0 - 0.5 * i as f32).find(|&s| fit(s)).unwrap_or(4.0) };
        fits = fit(size);
        for (i, line) in wrap(&text, inner_w / size).into_iter().enumerate() {
            let line = line.trim_end().to_string();
            lines.push((at(&line, size), b.h - pad - (font().ascent + i as f32 * line_em) * size, line));
        }
    } else {
        let text = text.replace('\n', " ");
        let cells = int(b"MaxLen").filter(|&n| n > 0 && kind == FieldKind::Text && ff & COMB != 0).map(|n| n as usize);
        let tall = ((b.h - 2.0 * b.border) / line_em * 0.9).clamp(4.0, 144.0);
        let wide = |s: f32| cells.is_some() || font().width(&text) * s <= inner_w + 0.5;
        size = match style.size {
            s if s > 0.0 => s,
            _ => match cells {
                Some(n) => tall.min(b.w / n as f32 * 1.2),
                None => tall.min(inner_w / font().width(&text).max(0.01)).max(4.0),
            },
        };
        let baseline = (b.h - line_em * size) / 2.0 + font().descent * size;
        match cells {
            Some(n) => {
                let cell = b.w / n as f32;
                let used = text.chars().count().min(n);
                let first = match quadding { 1 => (n - used) / 2, 2 => n - used, _ => 0 };
                for (i, c) in text.chars().take(n).enumerate() {
                    let c = c.to_string();
                    lines.push(((first + i) as f32 * cell + (cell - font().width(&c) * size) / 2.0, baseline, c));
                }
                fits = text.chars().count() <= n;
            }
            None => {
                fits = wide(size);
                // Text too long for its field shows its beginning, however it is aligned.
                lines.push((if fits { at(&text, size) } else { pad }, baseline, text));
            }
        }
    }
    ops.push_str(&format!("BT /AnvText {size:.3} Tf {}\n", style.color));
    for (x, y, line) in lines {
        ops.push_str(&format!("1 0 0 1 {x:.3} {y:.3} Tm <{}> Tj\n", hex(&line)));
    }
    ops.push_str("ET\nQ\nEMC\n");
    let ap = b.stream(doc, ops, dictionary! { "Font" => dictionary! { "AnvText" => font_id } });
    doc.get_dictionary_mut(widget).ok()?.set("AP", dictionary! { "N" => ap });
    Some(fits)
}

/// An assembled page as the form tree sees it.
pub struct FormPage {
    pub page: ObjectId,
    /// Which source it came from, and how many earlier output pages show the same one.
    pub source: usize,
    pub copy: usize,
}

/// One field of the output with everything it inherited written out.
struct NewField {
    owner: (usize, usize),
    path: Vec<String>,
    dict: Dictionary,
    widgets: Vec<ObjectId>,
}

/// Rebuilds a working `/AcroForm` for the assembled pages. `forms` are the `/AcroForm`
/// dictionaries of the sources. Fields of different sources and of duplicated pages stay
/// independent: a name that is taken gets a number appended.
pub fn rebuild(doc: &mut Document, pages: &[FormPage], forms: &[Option<Dictionary>]) {
    let mut fields: Vec<NewField> = Vec::new();
    let mut index: HashMap<(usize, usize, Vec<String>, Vec<u8>), usize> = HashMap::new();
    // Written once every page is read: duplicates start from the untouched originals.
    let mut stripped: Vec<(ObjectId, Dictionary)> = Vec::new();
    for p in pages {
        let mut annots = annotations(doc, p.page);
        let mut any = false;
        for a in &mut annots {
            let Ok(original) = a.as_reference() else { continue };
            let Ok(d) = doc.get_dictionary(original) else { continue };
            if get_name(doc, d, b"Subtype") != Some(b"Widget") {
                continue;
            }
            any = true;
            let field = field_of(doc, original);
            let mut widget = d.clone();
            FIELD_KEYS.iter().filter(|k| **k != b"DA" && **k != b"Q").for_each(|k| drop(widget.remove(k)));
            widget.set("P", Object::Reference(p.page));
            let form = forms[p.source].as_ref();
            let kind = attr(doc, field, b"FT").and_then(|t| t.as_name().ok().map(<[u8]>::to_vec)).filter(|t| t != b"Sig");
            // Duplicated pages share their widgets; every copy needs its own.
            let id = if p.copy == 0 { original } else { doc.new_object_id() };
            *a = Object::Reference(id);
            let Some(kind) = kind else {
                // A signature no longer covers a rebuilt file: only its picture stays.
                stripped.push((id, widget));
                continue;
            };
            let mut path = path(doc, field);
            if path.is_empty() {
                path.push(format!("Field{}", field.0));
            }
            let at = *index.entry((p.source, p.copy, path.clone(), kind)).or_insert_with(|| {
                let mut dict = Dictionary::new();
                for k in [&b"FT"[..], b"Ff", b"V", b"DV", b"DA", b"Q", b"MaxLen", b"Opt", b"I"] {
                    let v = attr(doc, field, k).or_else(|| if k == b"DA" { dict_get(doc, form?, k).cloned() } else { None });
                    if let Some(v) = v {
                        dict.set(k, v);
                    }
                }
                let own = doc.get_dictionary(field).ok();
                for k in [&b"TU"[..], b"TM", b"AA"] {
                    if let Some(v) = own.and_then(|o| dict_get(doc, o, k)) {
                        dict.set(k, v.clone());
                    }
                }
                fields.push(NewField { owner: (p.source, p.copy), path, dict, widgets: vec![] });
                fields.len() - 1
            });
            fields[at].widgets.push(id);
            stripped.push((id, widget));
        }
        if any {
            if let Ok(d) = doc.get_dictionary_mut(p.page) {
                d.set("Annots", annots);
            }
        }
    }
    doc.objects.extend(stripped.into_iter().map(|(id, d)| (id, Object::Dictionary(d))));
    if fields.is_empty() {
        return;
    }

    let mut roots: HashMap<(usize, usize, String), String> = HashMap::new();
    let mut taken: HashSet<String> = HashSet::new();
    let owners: Vec<(usize, usize)> = fields.iter().map(|f| f.owner).fold(Vec::new(), |mut v, o| { if !v.contains(&o) { v.push(o) } v });
    for (s, c) in owners {
        let names: Vec<String> = fields.iter().filter(|f| f.owner == (s, c)).map(|f| f.path[0].clone()).collect();
        let mine: HashSet<&String> = names.iter().collect();
        let mut fresh = Vec::new();
        for n in &names {
            if roots.contains_key(&(s, c, n.clone())) {
                continue;
            }
            let name = if taken.contains(n) { (2..).map(|k| format!("{n}_{k}")).find(|x| !taken.contains(x) && !mine.contains(x)).unwrap() } else { n.clone() };
            roots.insert((s, c, n.clone()), name.clone());
            fresh.push(name);
        }
        taken.extend(fresh);
    }

    // Default resources of all sources: viewers need the fonts when somebody edits a field.
    let mut fonts = Dictionary::new();
    let mut renamed: HashMap<(usize, Vec<u8>), String> = HashMap::new();
    for (s, form) in forms.iter().enumerate() {
        let list = form.as_ref().and_then(|f| dict_get(doc, f, b"DR")).and_then(|d| d.as_dict().ok()).and_then(|d| dict_get(doc, d, b"Font")).and_then(|d| d.as_dict().ok());
        for (name, font) in list.into_iter().flat_map(|l| l.iter()) {
            let base = |o: &Object| resolve_dict(doc, o).and_then(|d| get_name(doc, d, b"BaseFont").map(<[u8]>::to_vec));
            match fonts.get(name) {
                Err(_) => fonts.set(name.clone(), font.clone()),
                Ok(other) if other == font || base(other) == base(font) => {}
                Ok(_) => {
                    let new = (2..).map(|k| format!("{}_{k}", String::from_utf8_lossy(name))).find(|n| !fonts.has(n.as_bytes())).unwrap();
                    fonts.set(new.clone(), font.clone());
                    renamed.insert((s, name.clone()), new);
                }
            }
        }
    }
    if !fonts.has(b"Helv") {
        let helvetica = super::ocr::ocr_font(doc);
        fonts.set("Helv", helvetica);
    }
    let rename_font = |d: &mut Dictionary, s: usize| {
        let Some(da) = d.get(b"DA").ok().and_then(|o| o.as_str().ok()).map(|b| String::from_utf8_lossy(b).to_string()) else { return };
        let new: Vec<String> = da
            .split_whitespace()
            .map(|t| t.strip_prefix('/').and_then(|n| renamed.get(&(s, n.as_bytes().to_vec()))).map_or(t.to_string(), |n| format!("/{n}")))
            .collect();
        d.set("DA", Object::string_literal(new.join(" ")));
    };

    let mut top: Vec<Object> = Vec::new();
    #[allow(clippy::type_complexity)]
    let mut nodes: HashMap<(usize, usize, Vec<String>), (ObjectId, Vec<Object>)> = HashMap::new();
    let mut parents: Vec<(usize, usize, Vec<String>)> = Vec::new();
    for mut f in fields {
        let (s, c) = f.owner;
        rename_font(&mut f.dict, s);
        let name = |path: &[String]| if path.len() == 1 { roots[&(s, c, path[0].clone())].clone() } else { path[path.len() - 1].clone() };
        f.dict.set("T", text_string(&name(&f.path)));
        // A single widget is its own field, the form most files use.
        let id = if f.widgets.len() == 1 { f.widgets[0] } else { doc.new_object_id() };
        // Link up to the root, creating the nodes in between.
        let mut child = id;
        let mut parent = None;
        for depth in (1..f.path.len()).rev() {
            let key = (s, c, f.path[..depth].to_vec());
            let known = nodes.contains_key(&key);
            let node = nodes.entry(key.clone()).or_insert_with(|| {
                parents.push(key.clone());
                (doc.new_object_id(), vec![])
            });
            node.1.push(Object::Reference(child));
            parent = parent.or(Some(node.0));
            child = node.0;
            if known {
                break;
            }
            if depth == 1 {
                top.push(Object::Reference(child));
            }
        }
        match parent {
            Some(p) => f.dict.set("Parent", Object::Reference(p)),
            None => top.push(Object::Reference(id)),
        }
        for &w in &f.widgets {
            let Ok(d) = doc.get_dictionary_mut(w) else { continue };
            rename_font(d, s);
            if w == id {
                for (k, v) in f.dict.iter().filter(|(k, _)| !(d.has(k) && [&b"DA"[..], b"Q", b"AA"].contains(&k.as_slice()))).map(|(k, v)| (k.clone(), v.clone())).collect::<Vec<_>>() {
                    d.set(k, v);
                }
            } else {
                d.set("Parent", Object::Reference(id));
            }
        }
        if f.widgets.len() != 1 {
            f.dict.set("Kids", f.widgets.iter().map(|&w| Object::Reference(w)).collect::<Vec<_>>());
            doc.objects.insert(id, Object::Dictionary(f.dict));
        }
    }
    for key in parents {
        let (id, kids) = nodes[&key].clone();
        let (s, c, path) = key;
        let name = if path.len() == 1 { roots[&(s, c, path[0].clone())].clone() } else { path[path.len() - 1].clone() };
        let mut d = dictionary! { "T" => text_string(&name), "Kids" => kids };
        if path.len() > 1 {
            d.set("Parent", Object::Reference(nodes[&(s, c, path[..path.len() - 1].to_vec())].0));
        }
        doc.objects.insert(id, Object::Dictionary(d));
    }
    let form = doc.add_object(dictionary! {
        "Fields" => top, "DR" => dictionary! { "Font" => fonts }, "DA" => Object::string_literal("/Helv 0 Tf 0 g"),
    });
    if let Ok(c) = doc.catalog_mut() {
        c.set("AcroForm", Object::Reference(form));
    }
}

/// Drops fields whose widgets are gone. After a redaction that includes what a field still
/// says about a widget under a box: hidden copies of it and the name of a removed choice.
pub fn prune(doc: &mut Document, redacted: bool) {
    let Some(form) = acro_form(doc) else { return };
    let mut live: HashSet<ObjectId> = doc.get_pages().values().flat_map(|&p| widgets(doc, p)).collect();
    fn keep(doc: &mut Document, id: ObjectId, live: &mut HashSet<ObjectId>, redacted: bool, depth: u8) -> bool {
        let Ok(d) = doc.get_dictionary(id) else { return false };
        let Some(kids) = dict_get(doc, d, b"Kids").and_then(|k| k.as_array().ok()).cloned() else { return live.contains(&id) };
        let is_field = d.has(b"FT");
        let ids: Vec<ObjectId> = kids.iter().filter_map(|k| k.as_reference().ok()).collect();
        if depth > 32 {
            return false;
        }
        let mut kept: Vec<ObjectId> = ids.iter().copied().filter(|&k| keep(doc, k, live, redacted, depth + 1)).collect();
        if redacted && is_field && kept.len() < ids.len() {
            kept.retain(|k| {
                let hidden = doc.get_dictionary(*k).is_ok_and(|d| flags(doc, d) & HIDDEN != 0);
                if hidden {
                    live.remove(k);
                }
                !hidden
            });
            let button = doc.get_dictionary(id).ok().and_then(|d| get_name(doc, d, b"FT")) == Some(b"Btn");
            let states: Vec<Vec<u8>> = kept.iter().filter_map(|k| on_state(doc, doc.get_dictionary(*k).ok()?)).collect();
            if let Ok(d) = doc.get_dictionary_mut(id) {
                for k in [&b"V"[..], b"DV"] {
                    if button && d.get(k).and_then(|v| v.as_name()).is_ok_and(|v| !states.iter().any(|s| s == v)) {
                        d.set(k, Object::Name(b"Off".to_vec()));
                    }
                }
                if button {
                    d.remove(b"Opt");
                }
            }
        }
        if let Ok(d) = doc.get_dictionary_mut(id) {
            d.set("Kids", kept.iter().map(|&k| Object::Reference(k)).collect::<Vec<_>>());
        }
        !kept.is_empty()
    }
    let roots: Vec<ObjectId> = dict_get(doc, &form, b"Fields").and_then(|f| f.as_array().ok()).into_iter().flatten().filter_map(|f| f.as_reference().ok()).collect();
    let roots: Vec<Object> = roots.into_iter().filter(|&r| keep(doc, r, &mut live, redacted, 0)).map(Object::Reference).collect();
    if redacted {
        for page in doc.get_pages().into_values().collect::<Vec<_>>() {
            let dead: HashSet<ObjectId> = widgets(doc, page).into_iter().filter(|w| !live.contains(w)).collect();
            if !dead.is_empty() {
                let left: Vec<Object> = annotations(doc, page).into_iter().filter(|a| !a.as_reference().is_ok_and(|r| dead.contains(&r))).collect();
                if let Ok(d) = doc.get_dictionary_mut(page) {
                    d.set("Annots", left);
                }
            }
        }
    }
    let Ok(catalog) = doc.catalog_mut() else { return };
    if roots.is_empty() {
        catalog.remove(b"AcroForm");
        return;
    }
    let mut form = form;
    form.set("Fields", roots);
    let form = doc.add_object(form);
    if let Ok(c) = doc.catalog_mut() {
        c.set("AcroForm", Object::Reference(form));
    }
}

/// Turns every visible widget into page content and removes the form.
pub fn flatten(doc: &mut Document) -> Result<usize, String> {
    let resources = acro_form(doc).and_then(|f| dict_get(doc, &f, b"DR").cloned());
    let mut count = 0;
    for page in doc.get_pages().into_values().collect::<Vec<_>>() {
        let ids = widgets(doc, page);
        if ids.is_empty() {
            continue;
        }
        let mut ops = String::new();
        let mut page_resources = content::page_resources(doc, page);
        for &id in &ids {
            let Some((mut stream, place)) = appearance(doc, id) else { continue };
            stream.dict.set("Type", "XObject");
            stream.dict.set("Subtype", "Form");
            if let Some(r) = resources.as_ref().filter(|_| !stream.dict.has(b"Resources")) {
                stream.dict.set("Resources", r.clone());
            }
            let form = doc.add_object(stream);
            let name = format!("AnvFld{}", form.0);
            content::add_xobject(doc, &mut page_resources, name.as_bytes(), form);
            ops.push_str(&format!("q {:.5} {:.5} {:.5} {:.5} {:.3} {:.3} cm /{name} Do Q\n", place.a, place.b, place.c, place.d, place.e, place.f));
            count += 1;
        }
        let left: Vec<Object> = annotations(doc, page).into_iter().filter(|a| !a.as_reference().is_ok_and(|r| ids.contains(&r))).collect();
        let d = doc.get_dictionary_mut(page).map_err(|e| e.to_string())?;
        d.set("Resources", Object::Dictionary(page_resources));
        d.set("Annots", left);
        if !ops.is_empty() {
            content::wrap_and_append(doc, page, ops.into_bytes()).map_err(|e| e.to_string())?;
        }
    }
    if let Ok(c) = doc.catalog_mut() {
        c.remove(b"AcroForm");
    }
    Ok(count)
}

/// The appearance a widget shows and the matrix that puts it into the widget's rectangle.
fn appearance(doc: &Document, widget: ObjectId) -> Option<(Stream, Matrix)> {
    let d = doc.get_dictionary(widget).ok()?;
    let f = flags(doc, d);
    let screen_only = f & PRINT == 0 && field_flags(doc, field_of(doc, widget)) & PUSH_BUTTON != 0 && attr(doc, widget, b"FT").is_some_and(|t| t.as_name().is_ok_and(|t| t == b"Btn"));
    if f & HIDDEN != 0 || screen_only {
        return None;
    }
    let rect = content::obj_to_rect(doc, d.get(b"Rect").ok()?)?;
    let normal = dict_get(doc, dict_get(doc, d, b"AP")?.as_dict().ok()?, b"N")?;
    let stream = match normal {
        Object::Stream(s) => s.clone(),
        Object::Dictionary(states) => dict_get(doc, states, get_name(doc, d, b"AS")?)?.as_stream().ok()?.clone(),
        _ => return None,
    };
    let bbox = stream.dict.get(b"BBox").ok().and_then(|b| content::obj_to_rect(doc, b)).unwrap_or(Rect::new(0.0, 0.0, rect.width(), rect.height()));
    let matrix = dict_get(doc, &stream.dict, b"Matrix").and_then(|m| Matrix::from_operands(m.as_array().ok()?)).unwrap_or_default();
    let t = matrix.apply_rect(&bbox);
    if t.width() <= 0.0 || t.height() <= 0.0 {
        return None;
    }
    let (sx, sy) = (rect.width() / t.width(), rect.height() / t.height());
    Some((stream, Matrix::new(sx, 0.0, 0.0, sy, rect.x0 - t.x0 * sx, rect.y0 - t.y0 * sy)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::assembler::{assemble, extract_pages, PageSpec};
    use crate::pdf::testutil::form_pdf;

    fn assembled(doc: &Document, pages: &[u32]) -> Document {
        let sources: HashMap<String, &Document> = [("a".to_string(), doc)].into_iter().collect();
        let specs: Vec<PageSpec> = pages.iter().map(|&page_index| PageSpec { source_id: "a".into(), page_index, ..Default::default() }).collect();
        assemble(&sources, &specs).unwrap().0
    }

    fn summary(doc: &Document) -> Vec<(String, String, usize)> {
        list(doc).into_iter().map(|f| (f.key, f.values.concat(), f.widgets.len())).collect()
    }

    fn row(key: &str, value: &str, widgets: usize) -> (String, String, usize) {
        (key.into(), value.into(), widgets)
    }

    #[test]
    fn fills_text_and_radio_buttons_with_appearances() {
        let mut doc = form_pdf();
        let values = Values::from([("person.name".into(), vec!["Jürgen €".into()]), ("choice".into(), vec!["b".into()])]);
        assert_eq!(changed_places(&doc, &values).len(), 4);
        assert!(fill(&mut doc, &values).is_empty());
        assert_eq!(summary(&doc), [row("person.name", "Jürgen €", 2), row("choice", "b", 2)]);
        for (_, _, w, _) in all_widgets(&doc) {
            let d = doc.get_dictionary(w).unwrap();
            assert!(d.has(b"AP"), "{d:?}");
            if let Some(on) = on_state(&doc, d) {
                assert_eq!(get_name(&doc, d, b"AS"), Some(if on == b"b" { &b"b"[..] } else { b"Off" }));
            }
        }
        // Clearing works as well, and text that is too long is reported.
        fill(&mut doc, &Values::from([("person.name".into(), vec![]), ("choice".into(), vec![])]));
        assert_eq!(summary(&doc), [row("person.name", "", 2), row("choice", "", 2)]);
        assert_eq!(fill(&mut doc, &Values::from([("person.name".into(), vec!["long ".repeat(20)])])).len(), 2);
    }

    #[test]
    fn forms_survive_assembly_without_values_of_dropped_pages() {
        let doc = form_pdf();
        // Duplicates are filled in on their own, under a new name.
        assert_eq!(summary(&assembled(&doc, &[0, 1, 0])), [row("person.name", "old value", 2), row("choice", "", 2), row("person_2.name", "old value", 1), row("choice_2", "", 2)]);
        let second = assembled(&doc, &[1]);
        assert_eq!(summary(&second), [row("person.name", "old value", 1)]);
        assert_eq!(second.objects.values().filter(|o| o.as_dict().is_ok_and(|d| get_name(&second, d, b"Type") == Some(b"Page"))).count(), 1);
        let split = extract_pages(&assembled(&doc, &[0, 1]), 2..=2);
        assert_eq!(summary(&split), [row("person.name", "old value", 1)]);
        assert!(acro_form(&split).is_some());
    }

    #[test]
    fn flattening_draws_the_widgets_and_removes_the_form() {
        let mut doc = assembled(&form_pdf(), &[0]);
        fill(&mut doc, &Values::new());
        assert_eq!(flatten(&mut doc).unwrap(), 3);
        assert!(!has_form(&doc) && acro_form(&doc).is_none());
        let page = *doc.get_pages().get(&1).unwrap();
        assert!(String::from_utf8_lossy(&doc.get_page_content(page)).contains("1.00000 0.00000 0.00000 1.00000 100.000 700.000 cm"));
    }
}
