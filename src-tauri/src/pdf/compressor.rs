//! Vector-safe image compression.
//!
//! Only image XObjects are touched: each one is decoded, downsampled when its effective
//! resolution on the page exceeds the DPI cap, and re-encoded (JPEG for photographic
//! content, Flate for flat graphics and soft masks). Text, fonts, vector paths and
//! bookmarks pass through untouched.

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};

use flate2::{write::ZlibEncoder, Compression};
use image::{imageops::FilterType, DynamicImage, GrayImage, RgbImage};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use super::content::{self, dict_get, get_name, get_num, resolve};
use super::geom::Matrix;

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompressOptions {
    pub max_dpi: f32,
    pub jpeg_quality: u8,
    pub grayscale: bool,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompressStats {
    pub images_seen: usize,
    pub images_rewritten: usize,
    pub images_downsampled: usize,
    pub bytes_before: u64,
    pub bytes_after: u64,
}

/// 8-bit decoded pixels, 1 (gray) or 3 (RGB) channels.
#[derive(Debug, Clone)]
pub struct DecodedImage {
    pub width: u32,
    pub height: u32,
    pub channels: u8,
    pub pixels: Vec<u8>,
    pub was_jpeg: bool,
}

impl DecodedImage {
    pub fn to_dynamic(&self) -> Option<DynamicImage> {
        match self.channels {
            1 => GrayImage::from_raw(self.width, self.height, self.pixels.clone()).map(DynamicImage::ImageLuma8),
            3 => RgbImage::from_raw(self.width, self.height, self.pixels.clone()).map(DynamicImage::ImageRgb8),
            _ => None,
        }
    }

    pub fn from_dynamic(img: DynamicImage, was_jpeg: bool) -> Self {
        let (width, height) = (img.width(), img.height());
        match img {
            DynamicImage::ImageLuma8(g) => DecodedImage { width, height, channels: 1, pixels: g.into_raw(), was_jpeg },
            other => DecodedImage { width, height, channels: 3, pixels: other.to_rgb8().into_raw(), was_jpeg },
        }
    }

    pub fn to_gray(&self) -> DecodedImage {
        if self.channels == 1 {
            return self.clone();
        }
        let pixels = self
            .pixels
            .chunks_exact(3)
            .map(|p| ((p[0] as u32 * 299 + p[1] as u32 * 587 + p[2] as u32 * 114) / 1000) as u8)
            .collect();
        DecodedImage { channels: 1, pixels, ..self.clone() }
    }
}

/// Color component count of an image color space we can re-encode as 8-bit Gray/RGB.
fn simple_components(doc: &Document, cs: &Object) -> Option<u8> {
    match resolve(doc, cs) {
        Object::Name(n) => match n.as_slice() {
            b"DeviceGray" | b"CalGray" | b"G" => Some(1),
            b"DeviceRGB" | b"CalRGB" | b"RGB" => Some(3),
            _ => None,
        },
        Object::Array(a) => {
            let family = resolve(doc, a.first()?).as_name().ok()?;
            match family {
                b"ICCBased" => {
                    let n = content::resolve_dict(doc, a.get(1)?).and_then(|d| get_num(doc, d, b"N"))? as u8;
                    matches!(n, 1 | 3).then_some(n)
                }
                b"CalGray" => Some(1),
                b"CalRGB" => Some(3),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Decodes an image XObject when it is 8-bit Gray/RGB behind Flate/LZW/none, or a
/// Gray/RGB JPEG. Masks, indexed, CMYK and exotic filters return `None`.
pub fn decode_image(doc: &Document, stream: &Stream) -> Option<DecodedImage> {
    let d = &stream.dict;
    if dict_get(doc, d, b"ImageMask").and_then(|o| o.as_bool().ok()).unwrap_or(false) || d.has(b"Decode") {
        return None;
    }
    let width = get_num(doc, d, b"Width")? as u32;
    let height = get_num(doc, d, b"Height")? as u32;
    if width == 0 || height == 0 || (width as u64 * height as u64) > 100_000_000 {
        return None;
    }
    let comps = simple_components(doc, d.get(b"ColorSpace").ok()?)?;
    let filters: Vec<Vec<u8>> = stream.filters().ok()?.into_iter().map(|f| f.to_vec()).collect();
    match filters.last().map(|f| f.as_slice()) {
        Some(b"DCTDecode") if filters.len() == 1 => {
            let img = image::load_from_memory_with_format(&stream.content, image::ImageFormat::Jpeg).ok()?;
            let img = if comps == 1 { DynamicImage::ImageLuma8(img.to_luma8()) } else { DynamicImage::ImageRgb8(img.to_rgb8()) };
            (img.width() == width && img.height() == height).then(|| DecodedImage::from_dynamic(img, true))
        }
        Some(b"DCTDecode") | Some(b"JPXDecode") | Some(b"JBIG2Decode") | Some(b"CCITTFaxDecode") => None,
        _ => {
            if get_num(doc, d, b"BitsPerComponent")? as u32 != 8 {
                return None;
            }
            let pixels = if filters.is_empty() { stream.content.clone() } else { stream.decompressed_content().ok()? };
            let need = width as usize * height as usize * comps as usize;
            (pixels.len() >= need).then(|| DecodedImage { width, height, channels: comps, pixels: pixels[..need].to_vec(), was_jpeg: false })
        }
    }
}

pub fn encode_jpeg(img: &DecodedImage, quality: u8) -> Option<Vec<u8>> {
    if img.width > u16::MAX as u32 || img.height > u16::MAX as u32 {
        return None;
    }
    let mut buf = Vec::new();
    let enc = jpeg_encoder::Encoder::new(&mut buf, quality.clamp(1, 100));
    let ct = if img.channels == 1 { jpeg_encoder::ColorType::Luma } else { jpeg_encoder::ColorType::Rgb };
    enc.encode(&img.pixels, img.width as u16, img.height as u16, ct).ok()?;
    Some(buf)
}

pub fn encode_flate(data: &[u8]) -> Vec<u8> {
    let mut e = ZlibEncoder::new(Vec::new(), Compression::best());
    let _ = e.write_all(data);
    e.finish().unwrap_or_default()
}

/// Builds a replacement image stream from `img`, keeping unrelated keys (SMask, Intent…).
pub fn image_stream(base: &Dictionary, img: &DecodedImage, jpeg_quality: Option<u8>, keep_colorspace: bool) -> Option<Stream> {
    let mut dict = base.clone();
    let (data, filter) = match jpeg_quality {
        Some(q) => (encode_jpeg(img, q)?, "DCTDecode"),
        None => (encode_flate(&img.pixels), "FlateDecode"),
    };
    dict.set("Width", img.width as i64);
    dict.set("Height", img.height as i64);
    dict.set("BitsPerComponent", 8);
    dict.set("Filter", Object::Name(filter.as_bytes().to_vec()));
    dict.remove(b"DecodeParms");
    if !keep_colorspace {
        dict.set("ColorSpace", Object::Name(if img.channels == 1 { b"DeviceGray".to_vec() } else { b"DeviceRGB".to_vec() }));
    }
    let mut s = Stream::new(dict, data);
    s.allows_compression = false;
    Some(s)
}

/// Few distinct colors (sampled) means flat graphics, which compress better losslessly.
fn looks_like_graphics(img: &DecodedImage) -> bool {
    let c = img.channels as usize;
    let total = img.pixels.len() / c;
    let step = (total / 40_000).max(1);
    let mut seen = HashSet::new();
    for i in (0..total).step_by(step) {
        let px = &img.pixels[i * c..i * c + c];
        seen.insert(px.iter().fold(0u32, |a, &b| (a << 8) | b as u32));
        if seen.len() > 48 {
            return false;
        }
    }
    true
}

/// Largest placement (in points) of each image XObject across all pages, including
/// placements inside form XObjects.
pub fn image_placements(doc: &Document) -> HashMap<ObjectId, (f32, f32)> {
    fn walk(doc: &Document, data: &[u8], resources: &Dictionary, base: Matrix, depth: u8, out: &mut HashMap<ObjectId, (f32, f32)>) {
        let Ok(ops) = lopdf::content::Content::decode(data) else { return };
        let mut stack = vec![base];
        for op in &ops.operations {
            match op.operator.as_str() {
                "q" => stack.push(*stack.last().unwrap()),
                "Q" if stack.len() > 1 => {
                    stack.pop();
                }
                "cm" => {
                    if let Some(m) = Matrix::from_operands(&op.operands) {
                        let top = stack.last_mut().unwrap();
                        *top = m.then(top);
                    }
                }
                "Do" => {
                    let ctm = *stack.last().unwrap();
                    let Some(name) = op.operands.first().and_then(|o| o.as_name().ok()) else { continue };
                    let Some(id) = content::xobject_id(doc, resources, name) else { continue };
                    let Ok(Object::Stream(s)) = doc.get_object(id) else { continue };
                    match get_name(doc, &s.dict, b"Subtype") {
                        Some(b"Image") => {
                            let e = out.entry(id).or_insert((0.0, 0.0));
                            e.0 = e.0.max(ctm.scale_x());
                            e.1 = e.1.max(ctm.scale_y());
                            // Its soft mask is drawn at the same size.
                            if let Ok(Object::Reference(mid)) = s.dict.get(b"SMask") {
                                let e2 = out.entry(*mid).or_insert((0.0, 0.0));
                                e2.0 = e2.0.max(ctm.scale_x());
                                e2.1 = e2.1.max(ctm.scale_y());
                            }
                        }
                        Some(b"Form") if depth < 8 => {
                            let m = dict_get(doc, &s.dict, b"Matrix").and_then(|o| Matrix::from_operands(o.as_array().ok()?)).unwrap_or_default();
                            let res = dict_get(doc, &s.dict, b"Resources").and_then(|o| o.as_dict().ok()).cloned().unwrap_or_else(|| resources.clone());
                            if let Ok(data) = s.decompressed_content() {
                                walk(doc, &data, &res, m.then(&ctm), depth + 1, out);
                            } else {
                                walk(doc, &s.content, &res, m.then(&ctm), depth + 1, out);
                            }
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
    }
    let mut out = HashMap::new();
    for &pid in doc.get_pages().values() {
        let res = content::page_resources(doc, pid);
        walk(doc, &doc.get_page_content(pid), &res, Matrix::IDENTITY, 0, &mut out);
    }
    out
}

/// Steps from sharp to coarse, for shrinking a file until it fits under a size.
const STEPS: &[(f32, u8)] = &[
    (300.0, 90), (250.0, 86), (200.0, 82), (175.0, 78), (150.0, 75), (130.0, 70), (110.0, 65),
    (96.0, 58), (84.0, 50), (72.0, 42), (62.0, 35), (54.0, 30), (47.0, 25), (40.0, 20),
];

/// What to try, best first, when the wanted settings give too large a file.
pub fn steps_below(wanted: Option<&CompressOptions>) -> Vec<CompressOptions> {
    let grayscale = wanted.is_some_and(|w| w.grayscale);
    let coarser = |d: f32, q: u8| wanted.is_none_or(|w| (d <= w.max_dpi && q <= w.jpeg_quality) && (d < w.max_dpi || q < w.jpeg_quality));
    // Three more between each two, so little of the room is wasted.
    let between = STEPS.windows(2).flat_map(|w| (0..4).map(|i| (w[0], w[1], i as f32 / 4.0))).map(|(a, b, t)| (a.0 + (b.0 - a.0) * t, (a.1 as f32 + (b.1 as f32 - a.1 as f32) * t).round() as u8));
    between.chain(STEPS.last().copied()).map(|(d, q)| (d.round(), q)).filter(|&(d, q)| coarser(d, q)).map(|(max_dpi, jpeg_quality)| CompressOptions { max_dpi, jpeg_quality, grayscale }).collect()
}

/// Recompresses every eligible image XObject in place. Runs the per-image work on rayon.
pub fn compress_images(doc: &mut Document, opts: &CompressOptions, abort: &AtomicBool) -> CompressStats {
    compress_images_except(doc, opts, &HashSet::new(), abort)
}

/// The same, leaving some images as they are.
pub fn compress_images_except(doc: &mut Document, opts: &CompressOptions, keep: &HashSet<ObjectId>, abort: &AtomicBool) -> CompressStats {
    let placements = image_placements(doc);
    let smasks: HashSet<ObjectId> = doc
        .objects
        .values()
        .filter_map(|o| match o {
            Object::Stream(s) => s.dict.get(b"SMask").ok()?.as_reference().ok(),
            _ => None,
        })
        .collect();
    let candidates: Vec<(ObjectId, Stream)> = doc
        .objects
        .iter()
        .filter_map(|(id, o)| match o {
            Object::Stream(s) if !keep.contains(id) && s.dict.get(b"Subtype").and_then(|t| t.as_name()).map(|n| n == b"Image").unwrap_or(false) => {
                Some((*id, s.clone()))
            }
            _ => None,
        })
        .collect();

    let doc_ref: &Document = doc;
    let results: Vec<(ObjectId, Option<Stream>, u64, u64, bool)> = candidates
        .par_iter()
        .map(|(id, stream)| {
            let before = stream.content.len() as u64;
            if abort.load(Ordering::Relaxed) {
                return (*id, None, before, before, false);
            }
            let Some(mut img) = decode_image(doc_ref, stream) else { return (*id, None, before, before, false) };
            let is_mask = smasks.contains(id);
            let mut downsampled = false;
            if let Some(&(pw, ph)) = placements.get(id) {
                if pw > 0.5 && ph > 0.5 {
                    let dpi = (img.width as f32 * 72.0 / pw).min(img.height as f32 * 72.0 / ph);
                    if dpi > opts.max_dpi * 1.1 {
                        let scale = opts.max_dpi / dpi;
                        let nw = ((img.width as f32 * scale).round() as u32).max(1);
                        let nh = ((img.height as f32 * scale).round() as u32).max(1);
                        if let Some(dynimg) = img.to_dynamic() {
                            img = DecodedImage::from_dynamic(dynimg.resize_exact(nw, nh, FilterType::Triangle), img.was_jpeg);
                            downsampled = true;
                        }
                    }
                }
            }
            let gray = opts.grayscale && !is_mask && img.channels == 3;
            if gray {
                img = img.to_gray();
            }
            let lossless = is_mask || (!img.was_jpeg && looks_like_graphics(&img));
            let keep_cs = !gray && simple_components(doc_ref, stream.dict.get(b"ColorSpace").unwrap_or(&Object::Null)) == Some(img.channels);
            let new = image_stream(&stream.dict, &img, (!lossless).then_some(opts.jpeg_quality), keep_cs);
            match new {
                Some(s) if (s.content.len() as u64) < before || gray => {
                    let after = s.content.len() as u64;
                    (*id, Some(s), before, after, downsampled)
                }
                _ => (*id, None, before, before, false),
            }
        })
        .collect();

    let mut stats = CompressStats { images_seen: candidates.len(), ..Default::default() };
    for (id, new, before, after, downsampled) in results {
        stats.bytes_before += before;
        stats.bytes_after += after;
        if let Some(s) = new {
            stats.images_rewritten += 1;
            stats.images_downsampled += downsampled as usize;
            doc.objects.insert(id, Object::Stream(s));
        }
    }
    stats
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::testutil::image_pdf;

    fn first_image(doc: &Document) -> &Stream {
        doc.objects
            .values()
            .find_map(|o| match o {
                Object::Stream(s) if s.dict.get(b"Subtype").and_then(|t| t.as_name()).ok() == Some(b"Image") => Some(s),
                _ => None,
            })
            .unwrap()
    }

    #[test]
    fn downsamples_oversized_images_and_keeps_text() {
        // 1200x1200 px drawn at 2x2 inches = 600 DPI.
        let mut doc = image_pdf(1200, 1200, 144.0);
        let stats = compress_images(&mut doc, &CompressOptions { max_dpi: 150.0, jpeg_quality: 75, grayscale: false }, &AtomicBool::new(false));
        assert_eq!(stats.images_downsampled, 1);
        assert!(stats.bytes_after < stats.bytes_before / 4, "{stats:?}");
        let img = first_image(&doc);
        assert_eq!(img.dict.get(b"Width").unwrap().as_i64().unwrap(), 300);
        assert_eq!(img.dict.get(b"Filter").unwrap().as_name().unwrap(), b"DCTDecode");
        // Vector text survives untouched.
        let text_ops = crate::pdf::testutil::page_texts(&doc);
        assert_eq!(text_ops, vec!["Caption"]);
    }

    #[test]
    fn leaves_images_below_the_cap_at_full_resolution() {
        let mut doc = image_pdf(200, 200, 144.0); // 100 DPI
        compress_images(&mut doc, &CompressOptions { max_dpi: 150.0, jpeg_quality: 80, grayscale: false }, &AtomicBool::new(false));
        assert_eq!(first_image(&doc).dict.get(b"Width").unwrap().as_i64().unwrap(), 200);
    }

    #[test]
    fn steps_only_go_down_from_the_wanted_settings() {
        let all = steps_below(None);
        assert!(all.len() == 4 * (STEPS.len() - 1) + 1 && all.windows(2).all(|w| w[1].max_dpi < w[0].max_dpi && w[1].jpeg_quality <= w[0].jpeg_quality));
        let from = |max_dpi, jpeg_quality| steps_below(Some(&CompressOptions { max_dpi, jpeg_quality, grayscale: true }));
        let below = from(110.0, 65);
        assert_eq!((below[0].max_dpi, below[0].jpeg_quality, below[0].grayscale), (107.0, 63, true));
        assert!(from(300.0, 90).len() == all.len() - 1 && from(40.0, 20).is_empty());
        assert!(from(300.0, 60).iter().all(|o| o.jpeg_quality <= 60));
    }

    #[test]
    fn grayscale_conversion_switches_color_space() {
        let mut doc = image_pdf(400, 400, 144.0);
        compress_images(&mut doc, &CompressOptions { max_dpi: 300.0, jpeg_quality: 80, grayscale: true }, &AtomicBool::new(false));
        let img = first_image(&doc);
        assert_eq!(img.dict.get(b"ColorSpace").unwrap().as_name().unwrap(), b"DeviceGray");
        let decoded = decode_image(&doc, img).unwrap();
        assert_eq!(decoded.channels, 1);
    }
}
