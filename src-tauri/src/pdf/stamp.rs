//! A stamp on the finished pages: a word such as DRAFT, or a logo.
//!
//! It is painted after the redaction check and leaves out the redaction boxes, so these stay
//! solid. The stamp is one form object shared by all pages. `lib/stamp.ts` places the preview
//! by the same rules.

use lopdf::{dictionary, Dictionary, Document, Object, ObjectId, Stream};
use serde::Deserialize;

use super::content;
use super::geom::{display_to_user, Matrix, Rect};
use super::overlay;
use super::textfont::{self, font};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StampPosition {
    /// Rising from the bottom left to the top right.
    #[default]
    Diagonal,
    Center,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StampColor {
    #[default]
    Red,
    Gray,
    Blue,
    Black,
}

impl StampColor {
    fn rgb(self) -> &'static str {
        match self {
            StampColor::Red => "0.784 0.118 0.118",
            StampColor::Gray => "0.420 0.447 0.502",
            StampColor::Blue => "0.102 0.220 0.620",
            StampColor::Black => "0 0 0",
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Stamp {
    /// One line of text. Not used with a picture.
    #[serde(default)]
    pub text: String,
    /// A logo as a `data:` URL.
    #[serde(default)]
    pub image: Option<String>,
    #[serde(default)]
    pub position: StampPosition,
    /// Share of the largest size that fits on the page there.
    pub size: f32,
    pub opacity: f32,
    #[serde(default)]
    pub color: StampColor,
    /// Places in the output, or all pages.
    #[serde(default)]
    pub pages: Option<Vec<usize>>,
}

const FONT_SIZE: f32 = 100.0;
const LINE_HEIGHT: f32 = 1.2;
/// Largest distance from the page edges.
const MARGIN: f32 = 36.0;

/// Where a stamp sits on a page as displayed: its centre, width, and turn against the clock.
struct Place {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    angle: f32,
}

fn place(page_w: f32, page_h: f32, aspect: f32, position: StampPosition, size: f32) -> Place {
    use StampPosition::*;
    let margin = MARGIN.min(page_w.min(page_h) * 0.06);
    let (room_w, room_h) = (page_w - 2.0 * margin, page_h - 2.0 * margin);
    let angle = if position == Diagonal { room_h.atan2(room_w) } else { 0.0 };
    let (sin, cos) = angle.sin_cos();
    let w = size.clamp(0.01, 1.0) * (room_w / (cos + sin / aspect)).min(room_h / (sin + cos / aspect));
    let h = w / aspect;
    let x = match position {
        Diagonal | Center => page_w / 2.0,
        TopLeft | BottomLeft => margin + w / 2.0,
        TopRight | BottomRight => page_w - margin - w / 2.0,
    };
    let y = match position {
        Diagonal | Center => page_h / 2.0,
        TopLeft | TopRight => margin + h / 2.0,
        BottomLeft | BottomRight => page_h - margin - h / 2.0,
    };
    Place { x, y, w, h, angle }
}

/// The stamp as a form object with its size, or nothing if there is nothing to show.
fn form(doc: &mut Document, stamp: &Stamp) -> Result<Option<(ObjectId, f32, f32)>, String> {
    let (w, h, body, resources) = if let Some(url) = &stamp.image {
        let img = overlay::decode_data_url(url)?;
        let (w, h) = (img.width() as f32, img.height() as f32);
        let id = overlay::image_object(doc, &img);
        (w, h, format!("q {w} 0 0 {h} 0 0 cm /Logo Do Q\n"), dictionary! { "XObject" => dictionary! { "Logo" => id } })
    } else {
        let text = stamp.text.trim();
        let bad = font().unsupported(text);
        if !bad.is_empty() {
            return Err(format!("The stamp has characters that cannot be printed: {bad}"));
        }
        let w = font().width(text) * FONT_SIZE;
        if w <= 0.0 {
            return Ok(None);
        }
        let h = LINE_HEIGHT * FONT_SIZE;
        let baseline = h - (LINE_HEIGHT + font().ascent - font().descent) / 2.0 * FONT_SIZE;
        let codes: String = text.chars().filter_map(|c| font().glyph(c)).map(|(g, _)| format!("{g:04X}")).collect();
        let font = textfont::embed(doc);
        let body = format!("BT /Text {FONT_SIZE} Tf {} rg 0 {baseline:.3} Td <{codes}> Tj ET\n", stamp.color.rgb());
        (w, h, body, dictionary! { "Font" => dictionary! { "Text" => font } })
    };
    let dict = dictionary! {
        "Type" => "XObject", "Subtype" => "Form", "Resources" => resources,
        "BBox" => vec![0.into(), 0.into(), w.into(), h.into()],
        // One group, so that letters or pixels do not add up where they overlap.
        "Group" => dictionary! { "S" => "Transparency" },
    };
    let mut stream = Stream::new(dict, body.into_bytes());
    let _ = stream.compress();
    Ok(Some((doc.add_object(stream), w, h)))
}

/// Adds an entry under a name the page does not use yet: it may have been stamped before.
fn add(doc: &Document, resources: &mut Dictionary, kind: &str, id: ObjectId) -> String {
    let mut entries = content::dict_get(doc, resources, kind.as_bytes()).and_then(|o| o.as_dict().ok()).cloned().unwrap_or_default();
    let name = (id.0..).map(|n| format!("AnvStamp{n}")).find(|n| !entries.has(n.as_bytes())).unwrap_or_default();
    entries.set(name.clone(), Object::Reference(id));
    resources.set(kind, Object::Dictionary(entries));
    name
}

/// Stamps the pages, upright as displayed and inside their visible box. `redacted` are the
/// redaction boxes of each page in user space. Returns how many pages were stamped.
pub fn paint(doc: &mut Document, pages: &[ObjectId], stamp: &Stamp, redacted: &[Vec<Rect>]) -> Result<usize, String> {
    let chosen: Vec<usize> = (0..pages.len()).filter(|i| stamp.pages.as_ref().is_none_or(|p| p.contains(i))).collect();
    if chosen.is_empty() {
        return Ok(0);
    }
    let Some((form, form_w, form_h)) = form(doc, stamp)? else { return Ok(0) };
    let opacity = stamp.opacity.clamp(0.0, 1.0);
    let state = doc.add_object(dictionary! { "Type" => "ExtGState", "BM" => "Normal", "ca" => opacity, "CA" => opacity });
    for &i in &chosen {
        let page_id = pages[i];
        let bbox = content::page_box(doc, page_id);
        let rotation = content::page_rotation(doc, page_id);
        let (pw, ph) = if rotation % 180 == 0 { (bbox.width(), bbox.height()) } else { (bbox.height(), bbox.width()) };
        let p = place(pw, ph, form_w / form_h, stamp.position, stamp.size);
        let at = |x: f32, y: f32| display_to_user(&bbox, rotation, x / pw, y / ph);
        let (o, x, y) = (at(p.x, p.y), at(p.x + 100.0, p.y), at(p.x, p.y - 100.0));
        let unit = |q: (f32, f32)| (((q.0 - o.0) / 100.0).round(), ((q.1 - o.1) / 100.0).round());
        let (right, up) = (unit(x), unit(y));
        let (sin, cos) = p.angle.sin_cos();
        let along = (right.0 * cos + up.0 * sin, right.1 * cos + up.1 * sin);
        let across = (up.0 * cos - right.0 * sin, up.1 * cos - right.1 * sin);
        let scale = p.w / form_w;
        let to_user = Matrix::new(
            along.0 * scale,
            along.1 * scale,
            across.0 * scale,
            across.1 * scale,
            o.0 - along.0 * p.w / 2.0 - across.0 * p.h / 2.0,
            o.1 - along.1 * p.w / 2.0 - across.1 * p.h / 2.0,
        );
        let mut resources = content::page_resources(doc, page_id);
        let gs = add(doc, &mut resources, "ExtGState", state);
        let name = add(doc, &mut resources, "XObject", form);
        let clips = overlay::leave_out(&bbox, redacted.get(i).map_or(&[], |r| r));
        let ops = format!("q\n{clips}/{gs} gs\n{}/{name} Do\nQ\n", overlay::cm(&to_user));
        doc.get_dictionary_mut(page_id).map_err(|e| e.to_string())?.set("Resources", Object::Dictionary(resources));
        content::wrap_and_append(doc, page_id, ops.into_bytes()).map_err(|e| e.to_string())?;
    }
    Ok(chosen.len())
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::pdf::testutil::{page_texts, text_pdf};

    pub fn stamp(text: &str, position: StampPosition) -> Stamp {
        Stamp { text: text.into(), image: None, position, size: 0.5, opacity: 0.5, color: StampColor::Red, pages: None }
    }

    fn render(doc: &Document, page: u32) -> image::RgbImage {
        let mut bytes = Vec::new();
        doc.clone().save_to(&mut bytes).unwrap();
        crate::pdf::renderer::render_page(&bytes, None, page, 400, 0).unwrap().to_rgb8()
    }

    /// Bounds of everything that is not white, as shares of the page.
    fn ink(img: &image::RgbImage) -> Option<[f32; 4]> {
        let (w, h) = (img.width() as f32, img.height() as f32);
        img.enumerate_pixels().filter(|(_, _, p)| p.0.iter().any(|&v| v < 235)).fold(None, |r: Option<[f32; 4]>, (x, y, _)| {
            let (x, y) = (x as f32 / w, y as f32 / h);
            Some(r.map_or([x, y, x, y], |r| [r[0].min(x), r[1].min(y), r[2].max(x), r[3].max(y)]))
        })
    }

    #[test]
    fn a_full_size_stamp_fits_every_page() {
        for (w, h) in [(595.0, 842.0), (842.0, 595.0), (200.0, 2000.0), (50.0, 50.0)] {
            for aspect in [0.2, 1.0, 3.0, 20.0] {
                for position in [StampPosition::Diagonal, StampPosition::Center, StampPosition::TopLeft, StampPosition::BottomRight] {
                    let p = place(w, h, aspect, position, 1.0);
                    let (sin, cos) = p.angle.sin_cos();
                    let (half_w, half_h) = ((p.w * cos + p.h * sin) / 2.0, (p.w * sin + p.h * cos) / 2.0);
                    assert!(p.x - half_w >= -0.01 && p.x + half_w <= w + 0.01 && p.y - half_h >= -0.01 && p.y + half_h <= h + 0.01, "{w}x{h} {aspect} {position:?}");
                }
            }
        }
    }

    #[test]
    fn umlauts_are_written_and_missing_letters_refused() {
        let mut doc = text_pdf(&["one", "two", "three"]);
        let ids: Vec<_> = doc.get_pages().values().copied().collect();
        let n = paint(&mut doc, &ids, &Stamp { pages: Some(vec![0, 2, 9]), ..stamp("Entwurf für Ärzte", StampPosition::Diagonal) }, &[]).unwrap();
        assert_eq!(n, 2);
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).unwrap();
        if crate::pdf::renderer::init(None) {
            use crate::pdf::search::{search_pages, Query, SearchPage};
            let q: Query = serde_json::from_value(serde_json::json!({ "kind": "text", "text": "Entwurf für Ärzte", "matchCase": true, "wholeWord": false })).unwrap();
            let pages: Vec<_> = (0..3).map(|index| SearchPage { index, bbox: content::page_box(&doc, ids[0]), rotation: 0, words: None }).collect();
            let found: Vec<usize> = search_pages(&bytes, None, &pages, &q).unwrap().iter().map(|p| p.matches.len()).collect();
            assert_eq!(found, [1, 0, 1]);
        }
        assert_eq!(page_texts(&doc)[1], "two");
        assert!(paint(&mut doc, &ids, &stamp("漢", StampPosition::Center), &[]).unwrap_err().contains('漢'));
        assert_eq!(paint(&mut doc, &ids, &stamp("  ", StampPosition::Center), &[]).unwrap(), 0);
    }

    /// Reads the position back through pdfium, on turned and cropped pages.
    #[test]
    fn sits_where_it_is_displayed() {
        if !crate::pdf::renderer::init(None) {
            eprintln!("pdfium not available; skipping");
            return;
        }
        for rotate in [0, 90, 180, 270] {
            for (position, left, top) in [(StampPosition::TopLeft, true, true), (StampPosition::BottomRight, false, false)] {
                let mut doc = text_pdf(&[""]);
                let id = *doc.get_pages().get(&1).unwrap();
                let d = doc.get_dictionary_mut(id).unwrap();
                d.set("Rotate", rotate);
                d.set("CropBox", vec![100.into(), 100.into(), 500.into(), 700.into()]);
                paint(&mut doc, &[id], &Stamp { size: 0.3, opacity: 1.0, ..stamp("DRAFT", position) }, &[]).unwrap();
                let [x0, y0, x1, y1] = ink(&render(&doc, 0)).unwrap();
                assert!(if left { x0 > 0.02 && x1 < 0.45 } else { x0 > 0.55 && x1 < 0.98 }, "{rotate} {position:?} {x0} {x1}");
                assert!(if top { y1 < 0.3 } else { y0 > 0.7 }, "{rotate} {position:?} {y0} {y1}");
                assert!(x1 - x0 > y1 - y0, "upright at {rotate}");
            }
            // Diagonal: ink at the bottom left and the top right, none in the other corners.
            let mut doc = text_pdf(&[""]);
            let id = *doc.get_pages().get(&1).unwrap();
            doc.get_dictionary_mut(id).unwrap().set("Rotate", rotate);
            paint(&mut doc, &[id], &Stamp { size: 1.0, ..stamp("IIIIIIIIIIIIIIII", StampPosition::Diagonal) }, &[]).unwrap();
            let img = render(&doc, 0);
            let quarter = |x: u32, y: u32| {
                let (w, h) = (img.width() / 3, img.height() / 3);
                ink(&image::imageops::crop_imm(&img, x * (img.width() - w), y * (img.height() - h), w, h).to_image()).is_some()
            };
            assert_eq!([quarter(0, 0), quarter(1, 0), quarter(0, 1), quarter(1, 1)], [false, true, true, false], "{rotate}");
        }
    }

    #[test]
    fn a_logo_keeps_its_colour_shape_and_leaves_boxes_alone() {
        if !crate::pdf::renderer::init(None) {
            eprintln!("pdfium not available; skipping");
            return;
        }
        let logo = image::RgbaImage::from_pixel(40, 20, image::Rgba([0, 160, 0, 255]));
        let mut png = Vec::new();
        logo.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        use base64::Engine as _;
        let url = format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(png));
        let mut doc = text_pdf(&[""]);
        let id = *doc.get_pages().get(&1).unwrap();
        // The right half of the page is under a box.
        let half = Rect::new(306.0, 0.0, 612.0, 792.0);
        // Twice, as when a stamped file is stamped again.
        for size in [0.2, 0.5] {
            paint(&mut doc, &[id], &Stamp { image: Some(url.clone()), size, opacity: 0.5, ..stamp("", StampPosition::Center) }, &[vec![half]]).unwrap();
        }
        let img = render(&doc, 0);
        let [x0, y0, x1, y1] = ink(&img).unwrap();
        assert!((x0 - 0.265).abs() < 0.02 && (x1 - 0.5).abs() < 0.01, "{x0} {x1}");
        let ratio = (0.5 - x0) * 2.0 * 612.0 / ((y1 - y0) * 792.0);
        assert!((ratio - 2.0).abs() < 0.1, "{ratio}");
        let edge = img.get_pixel(120, img.height() / 2).0;
        assert!(edge[0].abs_diff(128) < 6 && edge[1].abs_diff(208) < 6, "half see-through: {edge:?}");
        let twice = img.get_pixel(190, img.height() / 2).0;
        assert!(twice[0] < 80, "both stamps are there: {twice:?}");
    }
}
