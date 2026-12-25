//! Visual marks painted onto pages: Greenshot-style obscured redactions (pixelate, blur)
//! and highlighter strokes.
//!
//! Obscured redactions are still true redactions. The redactor first strips every text,
//! image and vector object under the box and paints the black mask; only then is an
//! image of the original region drawn on top. That image is built from a coarse grid of
//! averaged blocks (a few blocks per text line), and for pixelation only that grid is
//! stored in the PDF, so it carries no more detail than the blocks you see. Blur is the
//! same grid, smoothly upscaled and blurred. A black box remains the only style that
//! leaves no trace of the original at all.

use image::{imageops, RgbImage};
use lopdf::{dictionary, Dictionary, Document, Object, ObjectId, Stream};
use serde::{Deserialize, Serialize};

use super::compressor::encode_flate;
use super::content;
use super::geom::{display_to_user, norm_rect_to_user, NormRect, Rect};

/// How a redacted area is covered once its content has been removed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RedactStyle {
    /// Opaque `#000000` box.
    #[default]
    Black,
    /// Mosaic of averaged blocks from the original region.
    Pixelate,
    /// The same block grid, smoothly blurred.
    Blur,
}

/// A redaction box in the displayed frame plus how it is covered.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Redaction {
    #[serde(flatten)]
    pub rect: NormRect,
    #[serde(default)]
    pub style: RedactStyle,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HighlightColor {
    #[default]
    Yellow,
    Green,
    Pink,
    Blue,
}

impl HighlightColor {
    /// Marker colours, multiplied onto the page.
    pub fn rgb(self) -> [f32; 3] {
        match self {
            Self::Yellow => [1.0, 0.92, 0.23],
            Self::Green => [0.56, 0.93, 0.56],
            Self::Pink => [1.0, 0.6, 0.8],
            Self::Blue => [0.55, 0.85, 1.0],
        }
    }
}

/// A highlighter stroke in the displayed frame.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Highlight {
    #[serde(flatten)]
    pub rect: NormRect,
    #[serde(default)]
    pub color: HighlightColor,
}

/// Block edge in PDF points for an obscured box: a few blocks per text line, never finer
/// than 5 pt, and no coarser than 14 pt so large areas still read as a mosaic.
pub fn block_size_pt(box_w_pt: f32, box_h_pt: f32) -> f32 {
    (box_w_pt.min(box_h_pt) / 3.0).clamp(5.0, 14.0)
}

/// Edge of the uniform tile each pixelation block is stored as.
pub const PIXEL_TILE: u32 = 8;

/// An obscured image ready to be placed over a redaction box.
pub struct ObscuredImage {
    pub image: RgbImage,
    /// Let viewers smooth the image when scaling (blur) or keep hard blocks (pixelate).
    pub interpolate: bool,
}

/// Averages `region` into blocks of `block_px` pixels; one output pixel per block.
fn block_grid(region: &RgbImage, block_px: u32) -> RgbImage {
    let block = block_px.max(1);
    let (w, h) = region.dimensions();
    let (gw, gh) = (w.div_ceil(block).max(1), h.div_ceil(block).max(1));
    let mut grid = RgbImage::new(gw, gh);
    for gy in 0..gh {
        for gx in 0..gw {
            let (x0, y0) = (gx * block, gy * block);
            let (x1, y1) = ((x0 + block).min(w), (y0 + block).min(h));
            let mut sum = [0u64; 3];
            let mut n = 0u64;
            for y in y0..y1 {
                for x in x0..x1 {
                    let p = region.get_pixel(x, y);
                    for c in 0..3 {
                        sum[c] += p[c] as u64;
                    }
                    n += 1;
                }
            }
            let n = n.max(1);
            grid.put_pixel(gx, gy, image::Rgb([(sum[0] / n) as u8, (sum[1] / n) as u8, (sum[2] / n) as u8]));
        }
    }
    grid
}

/// Builds the cover image for an obscured redaction of `region` (pixels of the original).
pub fn obscure(region: &RgbImage, style: RedactStyle, block_px: u32) -> Option<ObscuredImage> {
    let grid = block_grid(region, block_px);
    match style {
        RedactStyle::Black => None,
        RedactStyle::Pixelate => {
            // Each block becomes a uniform tile of identical pixels: hard edges in every
            // viewer (some smooth tiny images regardless of /Interpolate), no added detail.
            let (gw, gh) = grid.dimensions();
            let tiles = imageops::resize(&grid, gw * PIXEL_TILE, gh * PIXEL_TILE, imageops::FilterType::Nearest);
            Some(ObscuredImage { image: tiles, interpolate: false })
        }
        RedactStyle::Blur => {
            // Upscale the grid (it holds all the information there is) and blur it.
            const UP: u32 = 6;
            let (gw, gh) = grid.dimensions();
            let up = imageops::resize(&grid, gw * UP, gh * UP, imageops::FilterType::Triangle);
            Some(ObscuredImage { image: imageops::blur(&up, UP as f32 * 0.9), interpolate: true })
        }
    }
}

/// Crops `rect` (normalized, display frame) out of a page rendering.
pub fn crop_region(page: &RgbImage, rect: &NormRect) -> Option<RgbImage> {
    let (w, h) = page.dimensions();
    let x0 = ((rect.x * w as f32).floor().max(0.0) as u32).min(w.saturating_sub(1));
    let y0 = ((rect.y * h as f32).floor().max(0.0) as u32).min(h.saturating_sub(1));
    let x1 = (((rect.x + rect.w) * w as f32).ceil() as u32).clamp(x0 + 1, w);
    let y1 = (((rect.y + rect.h) * h as f32).ceil() as u32).clamp(y0 + 1, h);
    (w > 0 && h > 0).then(|| imageops::crop_imm(page, x0, y0, x1 - x0, y1 - y0).to_image())
}

/// The `cm` matrix that maps the unit square (image space) onto `rect` of the displayed
/// page, whose visible box is `bbox` shown at `rotation`.
pub fn placement(bbox: &Rect, rotation: i32, rect: &NormRect) -> [f32; 6] {
    let o = display_to_user(bbox, rotation, rect.x, rect.y + rect.h);
    let right = display_to_user(bbox, rotation, rect.x + rect.w, rect.y + rect.h);
    let up = display_to_user(bbox, rotation, rect.x, rect.y);
    [right.0 - o.0, right.1 - o.1, up.0 - o.0, up.1 - o.1, o.0, o.1]
}

fn add_resource(doc: &Document, resources: &mut Dictionary, category: &[u8], name: &[u8], id: ObjectId) {
    let mut entries = content::dict_get(doc, resources, category).and_then(|o| o.as_dict().ok()).cloned().unwrap_or_default();
    entries.set(name.to_vec(), Object::Reference(id));
    resources.set(category.to_vec(), Object::Dictionary(entries));
}

/// Draws obscured images over their (already redacted and masked) boxes.
pub fn paint_obscured(doc: &mut Document, page_id: ObjectId, items: &[(ObscuredImage, [f32; 6])]) -> Result<usize, String> {
    if items.is_empty() {
        return Ok(0);
    }
    let mut resources = content::page_resources(doc, page_id);
    let mut ops = String::new();
    for (i, (img, cm)) in items.iter().enumerate() {
        let (w, h) = img.image.dimensions();
        let stream = Stream::new(
            dictionary! {
                "Type" => "XObject",
                "Subtype" => "Image",
                "Width" => w as i64,
                "Height" => h as i64,
                "ColorSpace" => "DeviceRGB",
                "BitsPerComponent" => 8,
                "Interpolate" => img.interpolate,
                "Filter" => "FlateDecode",
            },
            encode_flate(img.image.as_raw()),
        );
        let id = doc.add_object(stream);
        let name = format!("AnvOb{i}");
        add_resource(doc, &mut resources, b"XObject", name.as_bytes(), id);
        ops.push_str(&format!(
            "q {:.4} {:.4} {:.4} {:.4} {:.3} {:.3} cm /{name} Do Q\n",
            cm[0], cm[1], cm[2], cm[3], cm[4], cm[5]
        ));
    }
    doc.get_dictionary_mut(page_id).map_err(|e| e.to_string())?.set("Resources", Object::Dictionary(resources));
    content::wrap_and_append(doc, page_id, ops.into_bytes()).map_err(|e| e.to_string())?;
    Ok(items.len())
}

/// Paints highlighter strokes (multiply blend: text underneath stays dark and selectable).
pub fn paint_highlights(doc: &mut Document, page_id: ObjectId, bbox: &Rect, rotation: i32, highlights: &[Highlight]) -> Result<usize, String> {
    if highlights.is_empty() {
        return Ok(0);
    }
    let gs = doc.add_object(dictionary! { "Type" => "ExtGState", "BM" => "Multiply", "ca" => 1.0 });
    let mut resources = content::page_resources(doc, page_id);
    add_resource(doc, &mut resources, b"ExtGState", b"AnvHL", gs);
    let mut ops = String::from("q /AnvHL gs\n");
    for h in highlights {
        let r = norm_rect_to_user(bbox, rotation, &h.rect);
        let [cr, cg, cb] = h.color.rgb();
        ops.push_str(&format!("{cr:.3} {cg:.3} {cb:.3} rg {:.3} {:.3} {:.3} {:.3} re f\n", r.x0, r.y0, r.width(), r.height()));
    }
    ops.push_str("Q\n");
    doc.get_dictionary_mut(page_id).map_err(|e| e.to_string())?.set("Resources", Object::Dictionary(resources));
    content::wrap_and_append(doc, page_id, ops.into_bytes()).map_err(|e| e.to_string())?;
    Ok(highlights.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixelate_keeps_only_the_block_grid() {
        // 20x10 region: left half black, right half white.
        let region = RgbImage::from_fn(20, 10, |x, _| if x < 10 { image::Rgb([0, 0, 0]) } else { image::Rgb([255, 255, 255]) });
        let out = obscure(&region, RedactStyle::Pixelate, 5).unwrap();
        assert_eq!(out.image.dimensions(), (4 * PIXEL_TILE, 2 * PIXEL_TILE), "one tile per 5 px block");
        assert!(!out.interpolate);
        assert_eq!(out.image.get_pixel(0, 0).0, [0, 0, 0]);
        assert_eq!(out.image.get_pixel(4 * PIXEL_TILE - 1, 2 * PIXEL_TILE - 1).0, [255, 255, 255]);
        // Every tile is uniform: the image holds exactly the block grid, nothing finer.
        for ty in 0..2 {
            for tx in 0..4 {
                let first = out.image.get_pixel(tx * PIXEL_TILE, ty * PIXEL_TILE);
                for y in 0..PIXEL_TILE {
                    for x in 0..PIXEL_TILE {
                        assert_eq!(out.image.get_pixel(tx * PIXEL_TILE + x, ty * PIXEL_TILE + y), first);
                    }
                }
            }
        }
        // A block straddling both halves is averaged.
        let mixed = RgbImage::from_fn(10, 5, |x, _| if x < 5 { image::Rgb([0, 0, 0]) } else { image::Rgb([200, 200, 200]) });
        assert_eq!(obscure(&mixed, RedactStyle::Pixelate, 10).unwrap().image.get_pixel(3, 3).0, [100, 100, 100]);
    }

    #[test]
    fn blur_is_smooth_and_black_has_no_cover() {
        let region = RgbImage::from_fn(30, 30, |x, _| if x < 15 { image::Rgb([0, 0, 0]) } else { image::Rgb([255, 255, 255]) });
        assert!(obscure(&region, RedactStyle::Black, 5).is_none());
        let out = obscure(&region, RedactStyle::Blur, 5).unwrap();
        assert!(out.interpolate);
        let mid = out.image.get_pixel(out.image.width() / 2, out.image.height() / 2).0[0];
        assert!(mid > 30 && mid < 225, "edge is blurred, got {mid}");
    }

    #[test]
    fn block_size_scales_with_the_box() {
        assert_eq!(block_size_pt(300.0, 12.0), 5.0);
        assert_eq!(block_size_pt(300.0, 30.0), 10.0);
        assert_eq!(block_size_pt(300.0, 300.0), 14.0);
    }

    #[test]
    fn placement_maps_the_unit_square_onto_the_box() {
        let bbox = Rect::new(0.0, 0.0, 600.0, 800.0);
        let r = NormRect { x: 0.1, y: 0.25, w: 0.5, h: 0.25 };
        // Unrotated: x 60..360, display y 0.25..0.5 -> user y 400..600.
        assert_eq!(placement(&bbox, 0, &r), [300.0, 0.0, 0.0, 200.0, 60.0, 400.0]);
        // Rotated 90: image x follows the display x axis, which runs up the user y axis.
        let m = placement(&bbox, 90, &r);
        let apply = |u: f32, v: f32| (m[0] * u + m[2] * v + m[4], m[1] * u + m[3] * v + m[5]);
        let corners = [apply(0.0, 0.0), apply(1.0, 1.0)];
        let user = norm_rect_to_user(&bbox, 90, &r);
        for (x, y) in corners {
            assert!(x >= user.x0 - 0.01 && x <= user.x1 + 0.01 && y >= user.y0 - 0.01 && y <= user.y1 + 0.01, "{corners:?} vs {user:?}");
        }
        assert!((m[0] * m[3] - m[1] * m[2]).abs() > 1.0, "non-degenerate");
    }
}
