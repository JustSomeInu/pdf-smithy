//! Fixture PDFs built in memory for unit tests.

use lopdf::content::{Content, Operation};
use lopdf::{dictionary, Document, Object, ObjectId, Stream, StringFormat};

use super::compressor::encode_flate;

fn base_doc() -> (Document, lopdf::ObjectId, lopdf::ObjectId) {
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    // Simple font with explicit 500-unit widths so glyph boxes are predictable.
    let font_id = doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => "Helvetica",
        "FirstChar" => 32,
        "Widths" => Object::Array(vec![Object::Integer(500); 95]),
    });
    (doc, pages_id, font_id)
}

fn finish(doc: &mut Document, pages_id: lopdf::ObjectId, kids: Vec<Object>) {
    let count = kids.len() as i64;
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => kids, "Count" => count, "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()] }),
    );
    let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog);
}

fn text_ops(text: &str, x: f32, y: f32, size: f32) -> Vec<Operation> {
    vec![
        Operation::new("BT", vec![]),
        Operation::new("Tf", vec!["F1".into(), size.into()]),
        Operation::new("Td", vec![x.into(), y.into()]),
        Operation::new("Tj", vec![Object::String(text.as_bytes().to_vec(), StringFormat::Literal)]),
        Operation::new("ET", vec![]),
    ]
}

fn add_page(doc: &mut Document, pages_id: lopdf::ObjectId, font_id: lopdf::ObjectId, ops: Vec<Operation>, xobjects: Option<lopdf::Dictionary>) -> Object {
    let content = doc.add_object(Stream::new(dictionary! {}, Content { operations: ops }.encode().unwrap()));
    let mut res = dictionary! { "Font" => dictionary! { "F1" => font_id } };
    if let Some(x) = xobjects {
        res.set("XObject", x);
    }
    doc.add_object(dictionary! { "Type" => "Page", "Parent" => pages_id, "Contents" => content, "Resources" => res }).into()
}

/// Two pages: the text field `person.name` on both, the radio group `choice` on the first.
pub fn form_pdf() -> Document {
    let mut doc = text_pdf(&["", ""]);
    let pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
    let state = |doc: &mut Document| doc.add_object(Stream::new(dictionary! { "Subtype" => "Form", "BBox" => vec![0.into(), 0.into(), 20.into(), 20.into()] }, b"0 0 20 20 re f".to_vec()));
    let (group, name, choice) = (doc.new_object_id(), doc.new_object_id(), doc.new_object_id());
    // One text field with a widget on each page, named by its parent.
    let places = [100, 400].map(|x: i64| vec![x.into(), 700.into(), (x + 150).into(), 720.into()]);
    let text: Vec<Object> = pages.iter().zip(places).map(|(&p, rect)| doc.add_object(dictionary! { "Subtype" => "Widget", "Parent" => name, "P" => p, "F" => 4, "Rect" => rect }).into()).collect();
    let radios: Vec<Object> = [("a", 100), ("b", 200)]
        .into_iter()
        .map(|(on, x)| {
            let (yes, off) = (state(&mut doc), state(&mut doc));
            let rect = vec![x.into(), 500.into(), (x + 20).into(), 520.into()];
            doc.add_object(dictionary! { "Subtype" => "Widget", "Parent" => choice, "F" => 4, "Rect" => rect, "AS" => "Off", "AP" => dictionary! { "N" => dictionary! { on => yes, "Off" => off } } }).into()
        })
        .collect();
    doc.objects.insert(group, dictionary! { "T" => Object::string_literal("person"), "FT" => "Tx", "Kids" => vec![name.into()] }.into());
    doc.objects.insert(name, dictionary! { "T" => Object::string_literal("name"), "Parent" => group, "V" => Object::string_literal("old value"), "Kids" => text.clone() }.into());
    doc.objects.insert(choice, dictionary! { "T" => Object::string_literal("choice"), "FT" => "Btn", "Ff" => 1 << 15, "Kids" => radios.clone() }.into());
    let first: Vec<Object> = std::iter::once(text[0].clone()).chain(radios).collect();
    doc.get_dictionary_mut(pages[0]).unwrap().set("Annots", first);
    doc.get_dictionary_mut(pages[1]).unwrap().set("Annots", vec![text[1].clone()]);
    doc.catalog_mut().unwrap().set("AcroForm", dictionary! { "Fields" => vec![group.into(), choice.into()], "DA" => Object::string_literal("/Helv 11 Tf 0 g") });
    doc
}

/// One page per entry, each showing its text at (72, 700) in 24pt.
pub fn text_pdf(texts: &[&str]) -> Document {
    let (mut doc, pages_id, font_id) = base_doc();
    let kids = texts.iter().map(|t| add_page(&mut doc, pages_id, font_id, text_ops(t, 72.0, 700.0, 24.0), None)).collect();
    finish(&mut doc, pages_id, kids);
    doc
}

/// One page per entry, its lines in 11pt from the top margin down.
pub fn lines_pdf(pages: &[Vec<String>]) -> Document {
    let (mut doc, pages_id, font_id) = base_doc();
    let kids = pages
        .iter()
        .map(|lines| {
            let ops = lines.iter().enumerate().flat_map(|(i, l)| text_ops(l, 72.0, 710.0 - 16.0 * i as f32, 11.0)).collect();
            add_page(&mut doc, pages_id, font_id, ops, None)
        })
        .collect();
    finish(&mut doc, pages_id, kids);
    drop_widths(&mut doc);
    doc
}

pub fn text_pdf_at(text: &str, x: f32, y: f32, size: f32) -> Document {
    let (mut doc, pages_id, font_id) = base_doc();
    let kid = add_page(&mut doc, pages_id, font_id, text_ops(text, x, y, size), None);
    finish(&mut doc, pages_id, vec![kid]);
    doc
}

/// Removes the fixture's explicit widths, leaving plain standard Helvetica.
pub fn drop_widths(doc: &mut Document) {
    for o in doc.objects.values_mut() {
        if let Object::Dictionary(d) = o {
            d.remove(b"Widths");
            d.remove(b"FirstChar");
        }
    }
}

/// A page with a `px`×`px` RGB gradient drawn as a `size`×`size` pt square at (72, 500),
/// plus a "Caption" text line.
pub fn image_pdf(px: u32, py: u32, size: f32) -> Document {
    let (mut doc, pages_id, font_id) = base_doc();
    let mut raw = Vec::with_capacity((px * py * 3) as usize);
    for y in 0..py {
        for x in 0..px {
            let n = ((x * 7 + y * 13) % 17) as u8;
            raw.extend_from_slice(&[(x * 255 / px) as u8 | 1, (y * 255 / py) as u8 | 1, 128 + n]);
        }
    }
    let img = doc.add_object(Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Image", "Width" => px as i64, "Height" => py as i64,
            "ColorSpace" => "DeviceRGB", "BitsPerComponent" => 8, "Filter" => "FlateDecode",
        },
        encode_flate(&raw),
    ));
    let mut ops = vec![
        Operation::new("q", vec![]),
        Operation::new("cm", vec![size.into(), 0.into(), 0.into(), size.into(), 72.into(), 500.into()]),
        Operation::new("Do", vec!["Im1".into()]),
        Operation::new("Q", vec![]),
    ];
    ops.extend(text_ops("Caption", 72.0, 450.0, 12.0));
    let kid = add_page(&mut doc, pages_id, font_id, ops, Some(dictionary! { "Im1" => img }));
    finish(&mut doc, pages_id, vec![kid]);
    doc
}

/// Adds an `/Info` dictionary and a catalog XMP packet.
pub fn with_metadata(doc: &mut Document) {
    let info = doc.add_object(dictionary! {
        "Author" => Object::string_literal("Jane Secret"),
        "Producer" => Object::string_literal("SecretWriter 9"),
        "CreationDate" => Object::string_literal("D:20240131120000+01'00'"),
    });
    doc.trailer.set("Info", info);
    let xmp = doc.add_object(Stream::new(
        dictionary! { "Type" => "Metadata", "Subtype" => "XML" },
        b"<x:xmpmeta xmlns:x='adobe:ns:meta/'><dc:creator>Jane Secret</dc:creator></x:xmpmeta>".to_vec(),
    ));
    let root = doc.trailer.get(b"Root").unwrap().as_reference().unwrap();
    doc.get_dictionary_mut(root).unwrap().set("Metadata", xmp);
}

/// Concatenated text of every string shown on each page, in page order.
pub fn page_texts(doc: &Document) -> Vec<String> {
    doc.get_pages()
        .values()
        .map(|&pid| {
            let content = Content::decode(&doc.get_page_content(pid)).unwrap();
            let mut s = String::new();
            for op in content.operations {
                let strings: Vec<&Object> = match op.operator.as_str() {
                    "Tj" | "'" => op.operands.iter().collect(),
                    "\"" => op.operands.get(2).into_iter().collect(),
                    "TJ" => op.operands.first().and_then(|a| a.as_array().ok()).map(|a| a.iter().collect()).unwrap_or_default(),
                    _ => vec![],
                };
                for o in strings {
                    if let Object::String(b, _) = o {
                        s.push_str(&String::from_utf8_lossy(b));
                    }
                }
            }
            s
        })
        .collect()
}
