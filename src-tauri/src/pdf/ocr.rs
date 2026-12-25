//! Offline OCR and invisible (`3 Tr`) text-layer injection.
//!
//! Text lines are always found with the `ocrs` detection model, then read by one of two
//! recognizers, chosen per run with [`OcrLanguage`]:
//!
//! * `English`: the `ocrs` recognition model (unaccented Latin letters only);
//! * `Latin`: PaddleOCR's PP-OCRv5 Latin recognizer (German umlauts and ß, French,
//!   Spanish, Polish and other Latin-script languages), run on the same `rten` runtime.
//!
//! Models download once into the user cache directory on first use; after that
//! recognition runs fully offline.

use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex};

use image::{DynamicImage, RgbImage};
use lopdf::{dictionary, Document, Object, ObjectId};
use ocrs::{ImageSource, OcrEngine, OcrEngineParams, TextItem};
use rten_imageproc::{BoundingRect, RotatedRect};
use rten_tensor::prelude::*;
use rten_tensor::NdTensor;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::content;
use super::geom::{display_to_user, NormRect, Rect};

/// ocrs models. Upstream notes these URLs are not guaranteed long-term; override with
/// `PDF_ANVIL_OCR_MODEL_BASE` or pre-seed `models_dir()` to bundle your own copies.
const OCRS_BASE: &str = "https://ocrs-models.s3-accelerate.amazonaws.com";
/// PP-OCRv5 Latin recognizer converted to ONNX (Apache-2.0), pinned to one revision and
/// verified by SHA-256. Override the host with `PDF_ANVIL_LATIN_MODEL_BASE`.
const LATIN_BASE: &str =
    "https://huggingface.co/monkt/paddleocr-onnx/resolve/7b02d0a30a07ba2b92ad1ff5a8941ae2c633de65/languages/latin";

/// Which recognizer reads the detected text lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OcrLanguage {
    /// ocrs recognizer: English and other unaccented text.
    #[default]
    English,
    /// PP-OCRv5 Latin recognizer: German (ä ö ü ß), French, Spanish, Polish, …
    Latin,
}

struct ModelFile {
    /// File name in `models_dir()`.
    name: &'static str,
    /// File name on the download host.
    remote: &'static str,
    base_env: &'static str,
    base: &'static str,
    sha256: Option<&'static str>,
}

const DETECTION: ModelFile =
    ModelFile { name: "text-detection.onnx", remote: "text-detection.onnx", base_env: "PDF_ANVIL_OCR_MODEL_BASE", base: OCRS_BASE, sha256: None };
const OCRS_RECOGNITION: ModelFile =
    ModelFile { name: "text-recognition.onnx", remote: "text-recognition.onnx", base_env: "PDF_ANVIL_OCR_MODEL_BASE", base: OCRS_BASE, sha256: None };
const LATIN_RECOGNITION: ModelFile = ModelFile {
    name: "latin-ppocrv5-rec.onnx",
    remote: "rec.onnx",
    base_env: "PDF_ANVIL_LATIN_MODEL_BASE",
    base: LATIN_BASE,
    sha256: Some("614ffc2d6d3902d360fad7f1b0dd455ee45e877069d14c4e51a99dc4ef144409"),
};
const LATIN_DICT: ModelFile = ModelFile {
    name: "latin-ppocrv5-dict.txt",
    remote: "dict.txt",
    base_env: "PDF_ANVIL_LATIN_MODEL_BASE",
    base: LATIN_BASE,
    sha256: Some("3c0a8a79b612653c25f765271714f71281e4e955962c153e272b7b8c1d2b13ff"),
};

fn model_files(lang: OcrLanguage) -> &'static [ModelFile] {
    match lang {
        OcrLanguage::English => &[DETECTION, OCRS_RECOGNITION],
        OcrLanguage::Latin => &[DETECTION, LATIN_RECOGNITION, LATIN_DICT],
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OcrWord {
    pub text: String,
    /// Word box in the source page's displayed frame.
    pub rect: NormRect,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrPageResult {
    pub text: String,
    pub words: Vec<OcrWord>,
    pub language: OcrLanguage,
}

pub fn models_dir() -> PathBuf {
    dirs::cache_dir().unwrap_or_else(std::env::temp_dir).join("pdf-anvil").join("models")
}

pub fn models_ready(lang: OcrLanguage) -> bool {
    model_files(lang).iter().all(|m| models_dir().join(m.name).is_file())
}

/// Downloads the models `lang` needs, reporting `(file, bytes_done, bytes_total)`.
/// Pinned files are checked against their SHA-256 before they are kept.
pub fn ensure_models(lang: OcrLanguage, progress: &dyn Fn(&str, u64, Option<u64>)) -> Result<(), String> {
    let dir = models_dir();
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    for m in model_files(lang) {
        let dest = dir.join(m.name);
        if dest.is_file() {
            continue;
        }
        let base = std::env::var(m.base_env).unwrap_or_else(|_| m.base.to_string());
        let url = format!("{}/{}", base.trim_end_matches('/'), m.remote);
        let mut resp = ureq::get(&url).call().map_err(|e| format!("downloading {}: {e}", m.name))?;
        let total = resp.body().content_length();
        let mut reader = resp.body_mut().with_config().limit(200 * 1024 * 1024).reader();
        let part = dir.join(format!("{}.part", m.name));
        let mut file = fs::File::create(&part).map_err(|e| e.to_string())?;
        let mut hasher = Sha256::new();
        let mut buf = vec![0u8; 64 * 1024];
        let mut done = 0u64;
        loop {
            let n = reader.read(&mut buf).map_err(|e| format!("downloading {}: {e}", m.name))?;
            if n == 0 {
                break;
            }
            file.write_all(&buf[..n]).map_err(|e| e.to_string())?;
            hasher.update(&buf[..n]);
            done += n as u64;
            progress(m.name, done, total);
        }
        file.sync_all().map_err(|e| e.to_string())?;
        drop(file);
        if let Some(expected) = m.sha256 {
            let got: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
            if got != expected {
                let _ = fs::remove_file(&part);
                return Err(format!("downloaded {} does not match its pinned checksum (got {got})", m.name));
            }
        }
        fs::rename(&part, &dest).map_err(|e| e.to_string())?;
    }
    Ok(())
}

enum Recognizer {
    /// The engine's own recognition model.
    Ocrs,
    /// PP-OCRv5 CTC recognizer: class 0 is blank, class `k` is `dict[k - 1]`, and the
    /// class after the dictionary is a space.
    Latin { model: Box<rten::Model>, dict: Vec<String> },
}

struct Backend {
    engine: OcrEngine,
    recognizer: Recognizer,
}

static BACKENDS: LazyLock<Mutex<HashMap<OcrLanguage, Arc<Backend>>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// The shared backend for `lang`, loading its models from the cache on first use.
fn backend(lang: OcrLanguage) -> Result<Arc<Backend>, String> {
    let mut slot = BACKENDS.lock().map_err(|_| "OCR engine lock poisoned")?;
    if let Some(b) = slot.get(&lang) {
        return Ok(b.clone());
    }
    if !models_ready(lang) {
        return Err("OCR models are not downloaded yet".into());
    }
    let dir = models_dir();
    let load = |m: &ModelFile| rten::Model::load_file(dir.join(m.name)).map_err(|e| format!("loading {}: {e}", m.name));
    let detection = Some(load(&DETECTION)?);
    let backend = match lang {
        OcrLanguage::English => Backend {
            engine: OcrEngine::new(OcrEngineParams { detection_model: detection, recognition_model: Some(load(&OCRS_RECOGNITION)?), ..Default::default() })
                .map_err(|e| e.to_string())?,
            recognizer: Recognizer::Ocrs,
        },
        OcrLanguage::Latin => {
            let dict: Vec<String> = fs::read_to_string(dir.join(LATIN_DICT.name))
                .map_err(|e| e.to_string())?
                .lines()
                .map(|l| l.trim_end_matches('\r').to_string())
                .collect();
            Backend {
                engine: OcrEngine::new(OcrEngineParams { detection_model: detection, ..Default::default() }).map_err(|e| e.to_string())?,
                recognizer: Recognizer::Latin { model: Box::new(load(&LATIN_RECOGNITION)?), dict },
            }
        }
    };
    let backend = Arc::new(backend);
    slot.insert(lang, backend.clone());
    Ok(backend)
}

/// A recognized word with its box in image pixels.
struct PixelWord {
    text: String,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
}

/// Recognizes words in a rendered page image.
pub fn recognize(img: &DynamicImage, lang: OcrLanguage) -> Result<OcrPageResult, String> {
    let backend = backend(lang)?;
    let engine = &backend.engine;
    let rgb = img.to_rgb8();
    let (w, h) = rgb.dimensions();
    let source = ImageSource::from_bytes(rgb.as_raw(), (w, h)).map_err(|e| e.to_string())?;
    let input = engine.prepare_input(source).map_err(|e| e.to_string())?;
    let word_rects = engine.detect_words(&input).map_err(|e| e.to_string())?;
    let line_rects = engine.find_text_lines(&input, &word_rects);

    let mut lines: Vec<Vec<PixelWord>> = Vec::new();
    match &backend.recognizer {
        Recognizer::Ocrs => {
            for line in engine.recognize_text(&input, &line_rects).map_err(|e| e.to_string())?.iter().flatten() {
                let words = line
                    .words()
                    .filter_map(|word| {
                        let text = word.to_string();
                        if text.trim().is_empty() {
                            return None;
                        }
                        let r = word.bounding_rect();
                        Some(PixelWord { text, x0: r.left() as f32, y0: r.top() as f32, x1: r.right() as f32, y1: r.bottom() as f32 })
                    })
                    .collect();
                lines.push(words);
            }
        }
        Recognizer::Latin { model, dict } => {
            for line in &line_rects {
                lines.push(read_latin_line(model, dict, &rgb, line)?);
            }
        }
    }

    let (fw, fh) = (w as f32, h as f32);
    let mut words = Vec::new();
    let mut text = Vec::new();
    for line in lines.into_iter().filter(|l| !l.is_empty()) {
        text.push(line.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" "));
        for pw in line {
            words.push(OcrWord {
                text: pw.text,
                rect: NormRect { x: pw.x0 / fw, y: pw.y0 / fh, w: (pw.x1 - pw.x0).max(1.0) / fw, h: (pw.y1 - pw.y0).max(1.0) / fh },
            });
        }
    }
    Ok(OcrPageResult { text: text.join("\n"), words, language: lang })
}

/// Input height of the PP-OCRv5 recognizer.
const LATIN_HEIGHT: usize = 48;

/// Reads one detected line with the PP-OCRv5 recognizer. Word boxes come from the
/// detector when its word count matches; otherwise from the CTC time steps.
fn read_latin_line(model: &rten::Model, dict: &[String], rgb: &RgbImage, line: &[RotatedRect]) -> Result<Vec<PixelWord>, String> {
    let mut boxes: Vec<(f32, f32, f32, f32)> = line
        .iter()
        .map(|r| {
            let b = r.bounding_rect();
            (b.left(), b.top(), b.right(), b.bottom())
        })
        .collect();
    if boxes.is_empty() {
        return Ok(Vec::new());
    }
    boxes.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (w, h) = rgb.dimensions();
    let lx0 = boxes.iter().map(|b| b.0).fold(f32::MAX, f32::min).max(0.0);
    let ly0 = boxes.iter().map(|b| b.1).fold(f32::MAX, f32::min).max(0.0);
    let lx1 = boxes.iter().map(|b| b.2).fold(f32::MIN, f32::max).min(w as f32);
    let ly1 = boxes.iter().map(|b| b.3).fold(f32::MIN, f32::max).min(h as f32);
    if lx1 - lx0 < 2.0 || ly1 - ly0 < 2.0 {
        return Ok(Vec::new());
    }

    // Crop with a little margin, scale to the model height, normalize as PaddleOCR does
    // (BGR channel order, (x / 255 - 0.5) / 0.5, NCHW).
    let pad = ((ly1 - ly0) * 0.15).max(2.0);
    let cx0 = (lx0 - pad).max(0.0) as u32;
    let cy0 = (ly0 - pad).max(0.0) as u32;
    let cx1 = ((lx1 + pad).ceil() as u32).min(w);
    let cy1 = ((ly1 + pad).ceil() as u32).min(h);
    let crop = image::imageops::crop_imm(rgb, cx0, cy0, cx1 - cx0, cy1 - cy0).to_image();
    let tw = ((crop.width() as f32) * LATIN_HEIGHT as f32 / crop.height() as f32).ceil().clamp(16.0, 4096.0) as usize;
    let resized = image::imageops::resize(&crop, tw as u32, LATIN_HEIGHT as u32, image::imageops::FilterType::Triangle);
    let plane = LATIN_HEIGHT * tw;
    let mut data = vec![0f32; 3 * plane];
    for (x, y, p) in resized.enumerate_pixels() {
        let i = y as usize * tw + x as usize;
        for (c, ch) in [2usize, 1, 0].into_iter().enumerate() {
            data[c * plane + i] = (p[ch] as f32 / 255.0 - 0.5) / 0.5;
        }
    }
    let tensor = NdTensor::from_data([1, 3, LATIN_HEIGHT, tw], data);
    let out = model.run_one(tensor.view().into(), None).map_err(|e| format!("Latin recognizer: {e}"))?;
    let out: NdTensor<f32, 3> = out.try_into().map_err(|_| "Latin recognizer: unexpected output".to_string())?;
    let [_, steps, classes] = out.shape();
    if steps == 0 {
        return Ok(Vec::new());
    }

    // Greedy CTC decode, keeping the time step of every emitted character.
    let mut chars: Vec<(&str, usize)> = Vec::new();
    let mut prev = usize::MAX;
    for t in 0..steps {
        let mut best = 0;
        let mut best_v = f32::MIN;
        for c in 0..classes {
            let v = out[[0, t, c]];
            if v > best_v {
                best_v = v;
                best = c;
            }
        }
        if best != prev && best != 0 {
            chars.push((dict.get(best - 1).map(String::as_str).unwrap_or(" "), t));
        }
        prev = best;
    }

    // Split into words at spaces; each word spans its first to last time step.
    let step_px = crop.width() as f32 / steps as f32;
    let mut spans: Vec<(String, usize, usize)> = Vec::new();
    let mut in_word = false;
    for (s, t) in chars {
        if s.trim().is_empty() {
            in_word = false;
        } else if let (true, Some(word)) = (in_word, spans.last_mut()) {
            word.0.push_str(s);
            word.2 = t;
        } else {
            spans.push((s.to_string(), t, t));
            in_word = true;
        }
    }

    let use_detected = spans.len() == boxes.len();
    Ok(spans
        .into_iter()
        .enumerate()
        .map(|(i, (text, t0, t1))| {
            if use_detected {
                let b = boxes[i];
                PixelWord { text, x0: b.0, y0: b.1, x1: b.2, y1: b.3 }
            } else {
                let x0 = (cx0 as f32 + t0 as f32 * step_px).max(lx0);
                let x1 = (cx0 as f32 + (t1 + 1) as f32 * step_px).min(lx1);
                PixelWord { text, x0, y0: ly0, x1: x1.max(x0 + 1.0), y1: ly1 }
            }
        })
        .collect())
}

/// WinAnsi bytes for `s` (Latin-1 subset, `?` otherwise), escaped for a literal string.
fn winansi(s: &str) -> Vec<u8> {
    s.chars()
        .map(|c| match c as u32 {
            v @ (0x20..=0x7E | 0xA0..=0xFF) => v as u8,
            _ => winansi_extra(c).unwrap_or(b'?'),
        })
        .collect()
}

/// WinAnsiEncoding's 0x80–0x9F block (€, dashes, typographic quotes, …).
fn winansi_extra(c: char) -> Option<u8> {
    Some(match c {
        '€' => 0x80,
        '‚' => 0x82,
        'ƒ' => 0x83,
        '„' => 0x84,
        '…' => 0x85,
        '†' => 0x86,
        '‡' => 0x87,
        'ˆ' => 0x88,
        '‰' => 0x89,
        'Š' => 0x8A,
        '‹' => 0x8B,
        'Œ' => 0x8C,
        'Ž' => 0x8E,
        '‘' => 0x91,
        '’' => 0x92,
        '“' => 0x93,
        '”' => 0x94,
        '•' => 0x95,
        '–' => 0x96,
        '—' => 0x97,
        '˜' => 0x98,
        '™' => 0x99,
        'š' => 0x9A,
        '›' => 0x9B,
        'œ' => 0x9C,
        'ž' => 0x9E,
        'Ÿ' => 0x9F,
        _ => return None,
    })
}

/// Adds the shared invisible-text font to the document once.
pub fn ocr_font(doc: &mut Document) -> ObjectId {
    doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => "Helvetica",
        "Encoding" => "WinAnsiEncoding",
    })
}

/// Appends an invisible text layer for `words` to a page whose visible box is `bbox` and
/// whose (source) display rotation is `rotation`. Words intersecting `exclude` (redacted
/// regions) are skipped. Returns the number of words injected.
pub fn inject_text_layer(
    doc: &mut Document,
    page_id: ObjectId,
    font_id: ObjectId,
    bbox: &Rect,
    rotation: i32,
    words: &[OcrWord],
    exclude: &[Rect],
) -> Result<usize, String> {
    const AVG_WIDTH: f32 = 0.52; // Helvetica average advance, em
    let mut ops = String::from("BT\n3 Tr\n");
    let mut count = 0;
    for w in words {
        let r = &w.rect;
        let user = super::geom::norm_rect_to_user(bbox, rotation, r);
        if exclude.iter().any(|x| x.intersects(&user)) {
            continue;
        }
        let word = w.text.trim();
        if word.is_empty() {
            continue;
        }
        // A real trailing space, so text extraction and search see word breaks instead of
        // guessing them from the gaps between separately positioned words.
        let bytes = winansi(&format!("{word} "));
        let base_v = r.y + r.h * 0.8;
        let origin = display_to_user(bbox, rotation, r.x, base_v);
        let right = display_to_user(bbox, rotation, r.x + r.w, base_v);
        let top = display_to_user(bbox, rotation, r.x, r.y);
        let bottom = display_to_user(bbox, rotation, r.x, r.y + r.h);
        let (dx, dy) = (right.0 - origin.0, right.1 - origin.1);
        let width = (dx * dx + dy * dy).sqrt();
        let (hx, hy) = (top.0 - bottom.0, top.1 - bottom.1);
        let height = (hx * hx + hy * hy).sqrt();
        if width < 0.5 || height < 0.5 {
            continue;
        }
        let size = height * 0.9;
        let scale = 100.0 * width / (bytes.len() as f32 * AVG_WIDTH * size);
        let (ux, uy) = (dx / width, dy / width);
        let (vx, vy) = (hx / height, hy / height);
        let mut lit = Vec::with_capacity(bytes.len() + 2);
        for b in bytes {
            if matches!(b, b'(' | b')' | b'\\') {
                lit.push(b'\\');
            }
            lit.push(b);
        }
        ops.push_str(&format!(
            "/AnvOCR {size:.2} Tf {scale:.2} Tz {ux:.4} {uy:.4} {vx:.4} {vy:.4} {:.2} {:.2} Tm (",
            origin.0, origin.1
        ));
        ops.extend(lit.iter().map(|&b| b as char));
        ops.push_str(") Tj\n");
        count += 1;
    }
    if count == 0 {
        return Ok(0);
    }
    ops.push_str("ET\n");
    let mut resources = content::page_resources(doc, page_id);
    content::add_font(doc, &mut resources, b"AnvOCR", font_id);
    doc.get_dictionary_mut(page_id).map_err(|e| e.to_string())?.set("Resources", Object::Dictionary(resources));
    // Latin-1 bytes above 0x7F must be written raw, not via a lossy UTF-8 round trip.
    let raw: Vec<u8> = ops.chars().map(|c| c as u32 as u8).collect();
    content::wrap_and_append(doc, page_id, raw).map_err(|e| e.to_string())?;
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::testutil::{image_pdf, page_texts};

    #[test]
    fn winansi_covers_german_text() {
        assert_eq!(winansi("Grüße €5 – „Maß“"), b"Gr\xfc\xdfe \x805 \x96 \x84Ma\xdf\x93".to_vec());
        assert_eq!(winansi("ł"), b"?".to_vec());
    }

    #[test]
    fn injects_invisible_searchable_words() {
        let mut doc = image_pdf(50, 50, 144.0);
        let page = *doc.get_pages().get(&1).unwrap();
        let bbox = content::page_box(&doc, page);
        let font = ocr_font(&mut doc);
        let words = vec![
            OcrWord { text: "Invoice".into(), rect: NormRect { x: 0.1, y: 0.1, w: 0.2, h: 0.03 } },
            OcrWord { text: "Hidden".into(), rect: NormRect { x: 0.5, y: 0.5, w: 0.2, h: 0.03 } },
        ];
        let exclude = vec![super::super::geom::norm_rect_to_user(&bbox, 0, &NormRect { x: 0.45, y: 0.45, w: 0.3, h: 0.1 })];
        let n = inject_text_layer(&mut doc, page, font, &bbox, 0, &words, &exclude).unwrap();
        assert_eq!(n, 1);
        let content = String::from_utf8_lossy(&doc.get_page_content(page)).to_string();
        assert!(content.contains("3 Tr"));
        let texts = page_texts(&doc).join(" ");
        assert!(texts.contains("Invoice") && !texts.contains("Hidden"), "{texts}");
    }
}
