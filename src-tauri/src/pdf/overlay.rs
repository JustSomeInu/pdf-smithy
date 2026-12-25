//! Fill & sign: text, marks and signature pictures the user places on a page.
//!
//! Overlays are painted after redaction and its read-back check, on top of the page. A
//! redaction box still wins: letters and picture pixels that lie under one are left out of
//! the file, and what remains is clipped around the box.

use std::collections::HashMap;

use base64::Engine as _;
use image::{DynamicImage, ImageDecoder as _, ImageReader, RgbaImage};
use lopdf::{dictionary, Document, Object, ObjectId, Stream};
use serde::{Deserialize, Serialize};

use super::compressor::encode_flate;
use super::content;
use super::geom::{display_to_user, norm_rect_to_user, norm_rotation, Matrix, NormRect, Rect};
use super::redactor::glyph_hit;
use super::textfont::{self, font};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Ink {
    #[default]
    Black,
    Blue,
}

impl Ink {
    fn rgb(self) -> &'static str {
        match self {
            Ink::Black => "0 0 0",
            Ink::Blue => "0.102 0.220 0.620",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MarkShape {
    Check,
    Cross,
    Dot,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum OverlayItem {
    /// Lines of text starting at the top left corner of the box.
    Text { text: String, size_pt: f32, #[serde(default)] color: Ink },
    Mark { shape: MarkShape, #[serde(default)] color: Ink },
    /// A picture from the export job's image table, stretched over the box.
    Image { image_id: String },
}

/// One placed item, in the displayed frame of its page (before the user's crop).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Overlay {
    #[serde(flatten)]
    pub rect: NormRect,
    /// Clockwise turn of the item in that frame: pages rotated later take their items along.
    #[serde(default)]
    pub turn: i32,
    #[serde(flatten)]
    pub item: OverlayItem,
}

/// Line height and first baseline in multiples of the font size. The UI uses the same rule.
const LINE_HEIGHT: f32 = 1.2;

fn first_baseline() -> f32 {
    (LINE_HEIGHT + font().ascent - font().descent) / 2.0
}

/// Longest edge of a stored signature picture.
const MAX_IMAGE_PX: u32 = 1200;

/// Where an item sits: `to_user` maps points right of / above the box's own top left corner
/// (y is negative inside the box) to user space, and `w` / `h` is its upright size.
struct Frame {
    to_user: Matrix,
    w: f32,
    h: f32,
}

fn frame(bbox: &Rect, rotation: i32, o: &Overlay) -> Frame {
    let (pw, ph) = if rotation % 180 == 0 { (bbox.width(), bbox.height()) } else { (bbox.height(), bbox.width()) };
    let r = &o.rect;
    let (w, h) = (r.w * pw, r.h * ph);
    // The item's top left corner, its "right" and its "up", in displayed points (y down).
    let (corner, right, up, turned) = match norm_rotation(o.turn as i64) {
        90 => ((r.x + r.w, r.y), (0.0, 1.0), (1.0, 0.0), true),
        180 => ((r.x + r.w, r.y + r.h), (-1.0, 0.0), (0.0, 1.0), false),
        270 => ((r.x, r.y + r.h), (0.0, -1.0), (-1.0, 0.0), true),
        _ => ((r.x, r.y), (1.0, 0.0), (0.0, -1.0), false),
    };
    let at = |d: (f32, f32)| display_to_user(bbox, rotation, corner.0 + d.0 / pw, corner.1 + d.1 / ph);
    let (origin, x, y) = (at((0.0, 0.0)), at((right.0 * 100.0, right.1 * 100.0)), at((up.0 * 100.0, up.1 * 100.0)));
    let unit = |p: (f32, f32)| (((p.0 - origin.0) / 100.0).round(), ((p.1 - origin.1) / 100.0).round());
    let (x, y) = (unit(x), unit(y));
    Frame { to_user: Matrix::new(x.0, x.1, y.0, y.1, origin.0, origin.1), w: if turned { h } else { w }, h: if turned { w } else { h } }
}

pub fn cm(m: &Matrix) -> String {
    format!("{:.4} {:.4} {:.4} {:.4} {:.3} {:.3} cm\n", m.a, m.b, m.c, m.d, m.e, m.f)
}

/// `BT … ET` for the lines of a text, without the glyphs that lie under a redaction box.
fn text_ops(text: &str, size: f32, color: Ink, f: &Frame, boxes: &[Rect]) -> Option<String> {
    let mut ops = format!("BT /AnvText {size:.3} Tf {} rg\n", color.rgb());
    let mut shown = 0;
    for (i, line) in text.lines().enumerate() {
        let baseline = -(first_baseline() + LINE_HEIGHT * i as f32) * size;
        ops.push_str(&format!("1 0 0 1 0 {baseline:.3} Tm ["));
        let mut x = 0.0;
        for (glyph, advance) in line.chars().filter_map(|c| font().glyph(c)) {
            let cell = Rect::new(x, baseline - 0.25 * size, x + advance * size, baseline + 0.9 * size);
            if glyph_hit(boxes, &f.to_user.apply_rect(&cell)) {
                ops.push_str(&format!("{:.0} ", -advance * 1000.0));
            } else {
                ops.push_str(&format!("<{glyph:04X}>"));
                shown += 1;
            }
            x += advance * size;
        }
        ops.push_str("] TJ\n");
    }
    ops.push_str("ET\n");
    (shown > 0).then_some(ops)
}

/// The shapes are drawn in a unit square (y down), as in the UI.
fn mark_ops(shape: MarkShape, color: Ink, f: &Frame) -> String {
    let p = |x: f32, y: f32| format!("{:.3} {:.3}", x * f.w, -y * f.h);
    let stroke = format!("{} RG 1 J 1 j {:.3} w\n", color.rgb(), 0.12 * f.w.min(f.h));
    match shape {
        MarkShape::Check => format!("{stroke}{} m {} l {} l S\n", p(0.14, 0.56), p(0.4, 0.82), p(0.86, 0.2)),
        MarkShape::Cross => format!("{stroke}{} m {} l {} m {} l S\n", p(0.18, 0.18), p(0.82, 0.82), p(0.82, 0.18), p(0.18, 0.82)),
        MarkShape::Dot => format!("{} RG 1 J {:.3} w {} m {} l S\n", color.rgb(), 0.6 * f.w.min(f.h), p(0.5, 0.5), p(0.5, 0.5)),
    }
}

pub fn image_object(doc: &mut Document, img: &RgbaImage) -> ObjectId {
    let (w, h) = img.dimensions();
    let base = |space: &str| {
        dictionary! {
            "Type" => "XObject", "Subtype" => "Image", "Width" => w as i64, "Height" => h as i64,
            "ColorSpace" => space, "BitsPerComponent" => 8, "Filter" => "FlateDecode",
        }
    };
    // Fully transparent pixels can still hold a colour nobody sees: do not write it.
    let rgb: Vec<u8> = img.pixels().flat_map(|p| if p[3] == 0 { [255; 3] } else { [p[0], p[1], p[2]] }).collect();
    let mut dict = base("DeviceRGB");
    if img.pixels().any(|p| p[3] < 255) {
        let alpha: Vec<u8> = img.pixels().map(|p| p[3]).collect();
        let mask = doc.add_object(Stream::new(base("DeviceGray"), encode_flate(&alpha)));
        dict.set("SMask", mask);
    }
    doc.add_object(Stream::new(dict, encode_flate(&rgb)))
}

/// Clips what follows to everything except the boxes, on a page whose visible box is `bbox`.
pub fn leave_out(bbox: &Rect, boxes: &[Rect]) -> String {
    // One clip per box, as overlapping ones would cancel out.
    let clip = |b: &Rect| {
        format!(
            "{:.3} {:.3} {:.3} {:.3} re {:.3} {:.3} {:.3} {:.3} re W* n\n",
            bbox.x0.min(b.x0) - 1000.0,
            bbox.y0.min(b.y0) - 1000.0,
            bbox.width().max(b.width()) + 3000.0,
            bbox.height().max(b.height()) + 3000.0,
            b.x0,
            b.y0,
            b.width(),
            b.height()
        )
    };
    boxes.iter().map(clip).collect()
}

/// Makes the pixels under the boxes transparent. `unit_to_user` places the image's unit square.
fn cut_out(img: &mut RgbaImage, unit_to_user: &Matrix, boxes: &[Rect]) {
    let (w, h) = (img.width() as f32, img.height() as f32);
    let Some(inverse) = unit_to_user.inverse() else { return };
    for b in boxes {
        let uv = inverse.apply_rect(b);
        let xs = (uv.x0 * w).floor().clamp(0.0, w) as u32..(uv.x1 * w).ceil().clamp(0.0, w) as u32;
        let ys = ((1.0 - uv.y1) * h).floor().clamp(0.0, h) as u32..((1.0 - uv.y0) * h).ceil().clamp(0.0, h) as u32;
        for y in ys {
            for x in xs.clone() {
                img.put_pixel(x, y, image::Rgba([255, 255, 255, 0]));
            }
        }
    }
}

/// Paints overlays page by page, sharing one font and each picture across the document.
pub struct Painter {
    images: HashMap<String, RgbaImage>,
    font: Option<ObjectId>,
    placed: HashMap<String, ObjectId>,
}

impl Painter {
    /// Decodes the pictures (`data:` URLs by id) an export uses.
    pub fn new(images: &HashMap<String, String>) -> Result<Self, String> {
        let images = images.iter().map(|(id, url)| Ok((id.clone(), decode_data_url(url)?))).collect::<Result<_, String>>()?;
        Ok(Painter { images, font: None, placed: HashMap::new() })
    }

    /// The document's copy of the text font, embedded on first use.
    pub fn font(&mut self, doc: &mut Document) -> ObjectId {
        *self.font.get_or_insert_with(|| textfont::embed(doc))
    }

    /// Draws `overlays` on a page whose visible box is `bbox`, shown at `rotation`.
    /// `redacted` are the page's redaction boxes in user space. Returns how many items show.
    pub fn paint(&mut self, doc: &mut Document, page_id: ObjectId, bbox: &Rect, rotation: i32, overlays: &[Overlay], redacted: &[Rect]) -> Result<usize, String> {
        let mut resources = content::page_resources(doc, page_id);
        let mut ops = String::new();
        let mut count = 0;
        for o in overlays {
            let area = norm_rect_to_user(bbox, rotation, &o.rect);
            let boxes: Vec<Rect> = redacted.iter().copied().filter(|b| b.intersects(&area)).collect();
            let f = frame(bbox, rotation, o);
            let body = match &o.item {
                OverlayItem::Text { text, size_pt, color } => {
                    // A text can be wider than its box, so it is tested against every box.
                    let Some(body) = text_ops(text, *size_pt, *color, &f, redacted) else { continue };
                    let font = self.font(doc);
                    content::add_font(doc, &mut resources, b"AnvText", font);
                    body
                }
                OverlayItem::Mark { shape, color } => mark_ops(*shape, *color, &f),
                OverlayItem::Image { image_id } => {
                    let img = self.images.get(image_id).ok_or("a placed picture is missing from the export job")?;
                    let unit = Matrix::new(f.w, 0.0, 0.0, f.h, 0.0, -f.h);
                    let id = if boxes.is_empty() {
                        match self.placed.get(image_id) {
                            Some(id) => *id,
                            None => {
                                let id = image_object(doc, img);
                                self.placed.insert(image_id.clone(), id);
                                id
                            }
                        }
                    } else {
                        let mut img = img.clone();
                        cut_out(&mut img, &unit.then(&f.to_user), &boxes);
                        if img.pixels().all(|p| p[3] == 0) {
                            continue;
                        }
                        image_object(doc, &img)
                    };
                    let name = format!("AnvImg{}", id.0);
                    content::add_xobject(doc, &mut resources, name.as_bytes(), id);
                    format!("{}/{name} Do\n", cm(&unit))
                }
            };
            ops.push_str("q\n");
            ops.push_str(&leave_out(bbox, if matches!(o.item, OverlayItem::Text { .. }) { redacted } else { &boxes }));
            ops.push_str(&cm(&f.to_user));
            ops.push_str(&body);
            ops.push_str("Q\n");
            count += 1;
        }
        if count > 0 {
            doc.get_dictionary_mut(page_id).map_err(|e| e.to_string())?.set("Resources", Object::Dictionary(resources));
            content::wrap_and_append(doc, page_id, ops.into_bytes()).map_err(|e| e.to_string())?;
        }
        Ok(count)
    }
}

pub fn decode_data_url(url: &str) -> Result<RgbaImage, String> {
    let data = url.split_once("base64,").ok_or("not a picture")?.1;
    let bytes = base64::engine::general_purpose::STANDARD.decode(data).map_err(|_| "damaged picture data")?;
    Ok(image::load_from_memory(&bytes).map_err(|e| format!("cannot read a placed picture: {e}"))?.to_rgba8())
}

/// A signature picture ready for the UI, as a PNG data URL.
#[derive(Debug, Clone, Serialize)]
pub struct SignatureImage {
    pub url: String,
    pub w: u32,
    pub h: u32,
}

/// Turns light, colourless paper transparent and keeps the ink.
fn clear_paper(img: &mut RgbaImage) {
    let luma = |p: &image::Rgba<u8>| (p[0] as u32 * 299 + p[1] as u32 * 587 + p[2] as u32 * 114) / 1000;
    // Lighting varies across a photo, so the paper is measured per tile: its bright end.
    let (w, h) = img.dimensions();
    let tile = (w.max(h) / 12).max(16);
    let (tw, th) = (w.div_ceil(tile), h.div_ceil(tile));
    let mut paper = vec![0f32; (tw * th) as usize];
    for ty in 0..th {
        for tx in 0..tw {
            let mut histogram = [0u32; 256];
            let mut n = 0;
            for y in ty * tile..((ty + 1) * tile).min(h) {
                for x in tx * tile..((tx + 1) * tile).min(w) {
                    histogram[luma(img.get_pixel(x, y)) as usize] += 1;
                    n += 1;
                }
            }
            let mut left = n / 5;
            let level = (0..256).rev().find(|&l| left < histogram[l] || { left -= histogram[l]; false }).unwrap_or(255);
            paper[(ty * tw + tx) as usize] = level as f32;
        }
    }
    // A tile that is mostly ink has no paper level of its own.
    let brightest = paper.iter().copied().fold(0.0, f32::max);
    paper.iter_mut().for_each(|p| *p = p.max(brightest * 0.5).max(1.0));
    let level = |x: u32, y: u32| {
        let at = |v: u32, n: u32| {
            let f = ((v as f32 + 0.5) / tile as f32 - 0.5).clamp(0.0, (n - 1) as f32);
            (f as u32, (f as u32 + 1).min(n - 1), f.fract())
        };
        let ((x0, x1, fx), (y0, y1, fy)) = (at(x, tw), at(y, th));
        let p = |x: u32, y: u32| paper[(y * tw + x) as usize];
        (p(x0, y0) * (1.0 - fx) + p(x1, y0) * fx) * (1.0 - fy) + (p(x0, y1) * (1.0 - fx) + p(x1, y1) * fx) * fy
    };
    for y in 0..h {
        for x in 0..w {
            let p = img.get_pixel_mut(x, y);
            let darkness = 1.0 - luma(p) as f32 / level(x, y);
            let alpha = ((darkness - 0.2) / 0.3).clamp(0.0, 1.0);
            p[3] = (p[3] as f32 * alpha) as u8;
        }
    }
}

/// Cuts away the fully transparent border.
fn trim(img: &RgbaImage) -> Option<RgbaImage> {
    let ink = img.enumerate_pixels().filter(|(_, _, p)| p[3] > 8).fold(None, |r: Option<(u32, u32, u32, u32)>, (x, y, _)| {
        Some(r.map_or((x, y, x, y), |(a, b, c, d)| (a.min(x), b.min(y), c.max(x), d.max(y))))
    });
    ink.map(|(a, b, c, d)| image::imageops::crop_imm(img, a, b, c - a + 1, d - b + 1).to_image())
}

/// Reads a PNG or JPEG file for use as a signature.
pub fn read_signature(bytes: &[u8], clear_background: bool) -> Result<SignatureImage, String> {
    let reader = ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().map_err(|e| e.to_string())?;
    let mut decoder = reader.into_decoder().map_err(|_| "This is not a PNG or JPEG picture")?;
    // Phones store the turn of a photo separately.
    let orientation = decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = DynamicImage::from_decoder(decoder).map_err(|e| format!("This picture cannot be read: {e}"))?;
    img.apply_orientation(orientation);
    if img.width().max(img.height()) > MAX_IMAGE_PX {
        img = img.resize(MAX_IMAGE_PX, MAX_IMAGE_PX, image::imageops::FilterType::Triangle);
    }
    let mut img = img.to_rgba8();
    if clear_background {
        clear_paper(&mut img);
    }
    let mut img = trim(&img).ok_or("The picture is empty: nothing in it is visible")?;
    img.pixels_mut().filter(|p| p[3] == 0).for_each(|p| *p = image::Rgba([255, 255, 255, 0]));
    let mut png = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).map_err(|e| e.to_string())?;
    let url = format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(png));
    Ok(SignatureImage { url, w: img.width(), h: img.height() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::testutil::text_pdf;

    fn text(rect: NormRect, turn: i32, s: &str) -> Overlay {
        Overlay { rect, turn, item: OverlayItem::Text { text: s.into(), size_pt: 20.0, color: Ink::Black } }
    }

    fn png_url(img: &RgbaImage) -> String {
        let mut png = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(png))
    }

    #[test]
    fn reads_the_json_the_ui_sends() {
        let o: Overlay = serde_json::from_str(r#"{"id":"o1","x":0.1,"y":0.2,"w":0.3,"h":0.04,"turn":90,"kind":"text","text":"Grüße","sizePt":12.5,"color":"blue"}"#).unwrap();
        assert_eq!(o.turn, 90);
        assert_eq!(o.item, OverlayItem::Text { text: "Grüße".into(), size_pt: 12.5, color: Ink::Blue });
        let o: Overlay = serde_json::from_str(r#"{"x":0,"y":0,"w":1,"h":1,"kind":"image","imageId":"s1"}"#).unwrap();
        assert_eq!(o.item, OverlayItem::Image { image_id: "s1".into() });
    }

    /// The frame's own corners must land on the displayed corners of the box, for every page
    /// rotation and turn.
    #[test]
    fn frames_cover_their_box_the_right_way_round() {
        let bbox = Rect::new(10.0, 20.0, 410.0, 620.0);
        let rect = NormRect { x: 0.2, y: 0.3, w: 0.25, h: 0.1 };
        let close = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 0.01 && (a.1 - b.1).abs() < 0.01;
        for rotation in [0, 90, 180, 270] {
            let at = |u: f32, v: f32| display_to_user(&bbox, rotation, u, v);
            let (tl, tr, br, bl) = (at(0.2, 0.3), at(0.45, 0.3), at(0.45, 0.4), at(0.2, 0.4));
            for (turn, top_left, top_right) in [(0, tl, tr), (90, tr, br), (180, br, bl), (270, bl, tl)] {
                let f = frame(&bbox, rotation, &text(rect, turn, ""));
                assert!(close(f.to_user.apply(0.0, 0.0), top_left), "{rotation} {turn}");
                assert!(close(f.to_user.apply(f.w, 0.0), top_right), "{rotation} {turn}");
            }
        }
    }

    #[test]
    fn letters_and_pixels_under_a_redaction_box_are_not_written() {
        let mut doc = text_pdf(&[""]);
        let page = *doc.get_pages().get(&1).unwrap();
        let bbox = content::page_box(&doc, page);
        let img = RgbaImage::from_pixel(100, 100, image::Rgba([200, 10, 10, 255]));
        let mut painter = Painter::new(&[("s".to_string(), png_url(&img))].into()).unwrap();
        // "AB" at 20pt from (61.2, top 79.2): the box covers the B only, and half the picture.
        let split = 61.2 + font().width("A") * 20.0;
        let box_b = Rect::new(split, 680.0, 300.0, 720.0);
        let picture = Overlay { rect: NormRect { x: 200.0 / 612.0, y: 72.0 / 792.0, w: 200.0 / 612.0, h: 40.0 / 792.0 }, turn: 0, item: OverlayItem::Image { image_id: "s".into() } };
        let n = painter.paint(&mut doc, page, &bbox, 0, &[text(NormRect { x: 0.1, y: 0.1, w: 0.1, h: 0.03 }, 0, "AB"), picture], &[box_b]).unwrap();
        assert_eq!(n, 2);
        let ops = String::from_utf8(doc.get_page_content(page)).unwrap();
        let code = |c| format!("<{:04X}>", font().glyph(c).unwrap().0);
        assert!(ops.contains(&code('A')) && !ops.contains(&code('B')), "{ops}");
        let mask = doc.objects.values().filter_map(|o| o.as_stream().ok()).find(|s| s.dict.get(b"ColorSpace").and_then(|c| c.as_name()).ok() == Some(b"DeviceGray")).expect("mask");
        let alpha = mask.decompressed_content().unwrap();
        assert_eq!((alpha[0], alpha[49], alpha[51], alpha[99]), (0, 0, 255, 255));

        // Nothing at all is written for items completely under a box.
        let all = Rect::new(0.0, 0.0, 612.0, 792.0);
        assert_eq!(painter.paint(&mut doc, page, &bbox, 0, &[text(NormRect { x: 0.1, y: 0.1, w: 0.1, h: 0.03 }, 0, "AB")], &[all]).unwrap(), 0);
    }

    #[test]
    fn white_paper_becomes_transparent_and_is_trimmed() {
        // Unevenly lit grey paper with a dark blue stroke.
        let img = RgbaImage::from_fn(300, 200, |x, y| {
            if (100..200).contains(&x) && (90..110).contains(&y) { image::Rgba([20, 30, 90, 255]) } else { let v = 170 + (x / 5) as u8; image::Rgba([v, v, v, 255]) }
        });
        let mut png = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let kept = read_signature(&png, false).unwrap();
        assert_eq!((kept.w, kept.h), (300, 200));
        let cut = read_signature(&png, true).unwrap();
        assert_eq!((cut.w, cut.h), (100, 20));
        assert!(decode_data_url(&cut.url).unwrap().pixels().all(|p| p[3] > 200 && p[2] == 90));
        assert!(read_signature(b"%PDF-1.7", false).is_err());
    }
}
