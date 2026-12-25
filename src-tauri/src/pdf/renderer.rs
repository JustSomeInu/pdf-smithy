//! Page inspection and rasterization through pdfium.
//!
//! pdfium (`libpdfium.dylib`, `libpdfium.so` or `pdfium.dll`) ships as a bundle resource
//! from `src-tauri/resources/` and is loaded at runtime from, in order:
//!
//! 1. Tauri's resource directory (`resources/` inside it, then the directory itself);
//! 2. the directory next to the executable (portable builds), and its `resources/`;
//! 3. `src-tauri/resources/` of the source tree (development builds);
//! 4. standard system library paths.
//!
//! `PDFIUM_DYNAMIC_LIB_PATH`, when set, names a directory to try before all of these.
//! Without pdfium the app still works for structural operations; only thumbnails, the
//! page viewer and OCR are unavailable.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

use base64::Engine as _;
use image::{codecs::jpeg::JpegEncoder, DynamicImage};
use pdfium_render::prelude::*;
use rayon::prelude::*;
use serde::Serialize;

use super::content;
use super::geom::norm_rotation;
use crate::error::{ApiError, ApiResult};

static PDFIUM: OnceLock<Result<Pdfium, String>> = OnceLock::new();

/// Directories searched for the pdfium library, most specific first.
pub fn search_dirs(resource_dir: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(p) = std::env::var_os("PDFIUM_DYNAMIC_LIB_PATH") {
        dirs.push(PathBuf::from(p));
    }
    if let Some(res) = resource_dir {
        dirs.push(res.join("resources"));
        dirs.push(res.to_path_buf());
    }
    if let Some(exe_dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)) {
        dirs.push(exe_dir.clone());
        dirs.push(exe_dir.join("resources"));
        // macOS bundle layout, in case the resource dir could not be resolved.
        dirs.push(exe_dir.join("../Resources/resources"));
    }
    dirs.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources"));
    if cfg!(target_os = "macos") {
        dirs.extend(["/opt/homebrew/lib", "/usr/local/lib"].map(PathBuf::from));
    } else if cfg!(target_os = "linux") {
        dirs.extend(["/usr/local/lib", "/usr/lib", "/usr/lib/x86_64-linux-gnu", "/usr/lib/aarch64-linux-gnu"].map(PathBuf::from));
    }
    let mut seen = std::collections::HashSet::new();
    dirs.retain(|d| seen.insert(d.clone()));
    dirs
}

/// Binds pdfium once; later calls are no-ops. Returns whether it is available.
pub fn init(resource_dir: Option<&Path>) -> bool {
    PDFIUM
        .get_or_init(|| {
            for dir in search_dirs(resource_dir) {
                let lib = Pdfium::pdfium_platform_library_name_at_path(&dir);
                if lib.is_file() {
                    match Pdfium::bind_to_library(&lib) {
                        Ok(b) => {
                            eprintln!("[pdf-anvil] pdfium: {}", lib.display());
                            return Ok(Pdfium::new(b));
                        }
                        Err(e) => eprintln!("[pdf-anvil] could not load {}: {e}", lib.display()),
                    }
                }
            }
            // Last resort: the dynamic loader's own search (LD_LIBRARY_PATH, PATH, ...).
            Pdfium::bind_to_system_library()
                .map(Pdfium::new)
                .map_err(|e| format!("pdfium library not found ({e}); run scripts/fetch_pdfium.sh"))
        })
        .is_ok()
}

pub fn pdfium() -> Result<&'static Pdfium, String> {
    match PDFIUM.get() {
        Some(Ok(p)) => Ok(p),
        Some(Err(e)) => Err(e.clone()),
        None => Err("pdfium not initialized".into()),
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PageInfo {
    pub index: u32,
    /// Displayed size in points (after `/Rotate`).
    pub width_pt: f32,
    pub height_pt: f32,
    pub rotation: i32,
    pub has_text: bool,
    pub paper: String,
}

/// Recognizes common paper sizes (either orientation, ±3 pt).
pub fn paper_name(w: f32, h: f32) -> String {
    const SIZES: &[(&str, f32, f32)] = &[
        ("A3", 841.9, 1190.6),
        ("A4", 595.3, 841.9),
        ("A5", 419.5, 595.3),
        ("Letter", 612.0, 792.0),
        ("Legal", 612.0, 1008.0),
        ("Tabloid", 792.0, 1224.0),
    ];
    let (s, l) = (w.min(h), w.max(h));
    SIZES
        .iter()
        .find(|(_, a, b)| (s - a).abs() < 3.0 && (l - b).abs() < 3.0)
        .map(|(n, ..)| n.to_string())
        .unwrap_or_else(|| "Custom".to_string())
}

/// Page sizes, rotation and text-layer status via pdfium.
pub fn inspect_pages(bytes: &[u8], password: Option<&str>) -> Result<Vec<PageInfo>, String> {
    let pdfium = pdfium()?;
    let doc = pdfium.load_pdf_from_byte_slice(bytes, password).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for (i, page) in doc.pages().iter().enumerate() {
        let (w, h) = (page.width().value, page.height().value);
        let rotation = match page.rotation() {
            Ok(PdfPageRenderRotation::Degrees90) => 90,
            Ok(PdfPageRenderRotation::Degrees180) => 180,
            Ok(PdfPageRenderRotation::Degrees270) => 270,
            _ => 0,
        };
        let has_text = page.text().map(|t| !t.chars().is_empty()).unwrap_or(false);
        out.push(PageInfo { index: i as u32, width_pt: w, height_pt: h, rotation, has_text, paper: paper_name(w, h) });
    }
    Ok(out)
}

/// Fallback inspection with lopdf only (no rendering available).
pub fn inspect_pages_lopdf(doc: &lopdf::Document) -> Vec<PageInfo> {
    doc.get_pages()
        .values()
        .enumerate()
        .map(|(i, &id)| {
            let bx = content::page_box(doc, id);
            let rotation = content::page_rotation(doc, id);
            let (w, h) = if rotation % 180 == 0 { (bx.width(), bx.height()) } else { (bx.height(), bx.width()) };
            PageInfo {
                index: i as u32,
                width_pt: w,
                height_pt: h,
                rotation,
                has_text: content::count_text_ops(doc, id) > 0,
                paper: paper_name(w, h),
            }
        })
        .collect()
}

pub(super) fn render_rotation(deg: i32) -> PdfPageRenderRotation {
    match norm_rotation(deg as i64) {
        90 => PdfPageRenderRotation::Degrees90,
        180 => PdfPageRenderRotation::Degrees180,
        270 => PdfPageRenderRotation::Degrees270,
        _ => PdfPageRenderRotation::None,
    }
}

/// Renders one page at `width_px` wide, with `extra_rotation` applied on top of `/Rotate`.
pub fn render_page(
    bytes: &[u8],
    password: Option<&str>,
    page_index: u32,
    width_px: u32,
    extra_rotation: i32,
) -> Result<DynamicImage, String> {
    let pdfium = pdfium()?;
    let doc = pdfium.load_pdf_from_byte_slice(bytes, password).map_err(|e| e.to_string())?;
    let page = doc.pages().get(page_index as PdfPageIndex).map_err(|e| e.to_string())?;
    // Size constraints apply before the extra rotation, so a quarter turn constrains the
    // pre-rotation height to get the requested output width.
    let w = width_px.clamp(16, 6000) as Pixels;
    let odd = norm_rotation(extra_rotation as i64) % 180 != 0;
    let mut cfg = if odd { PdfRenderConfig::new().set_target_height(w) } else { PdfRenderConfig::new().set_target_width(w) }
        .render_form_data(true)
        .render_annotations(true);
    if norm_rotation(extra_rotation as i64) != 0 {
        cfg = cfg.rotate(render_rotation(extra_rotation), true);
    }
    page.render_with_config(&cfg).and_then(|b| b.as_image()).map_err(|e| e.to_string())
}

/// Largest picture of a page, about A3 at 1200 DPI.
const MAX_PIXELS: f64 = 300_000_000.0;

/// Renders the given pages at a resolution, one after the other, and hands them to `take`.
pub fn render_pages(bytes: &[u8], dpi: u32, pages: &[usize], mut take: impl FnMut(usize, DynamicImage) -> ApiResult<()>) -> ApiResult<()> {
    let fail = |e: PdfiumError| ApiError::with_code(e.to_string(), "render");
    let doc = pdfium().map_err(|e| ApiError::with_code(e, "render"))?.load_pdf_from_byte_slice(bytes, None).map_err(fail)?;
    let page = |i: usize| doc.pages().get(i as PdfPageIndex).map_err(fail);
    let sizes: Vec<(f64, f64)> = pages.iter().map(|&i| page(i).map(|p| (p.width().value as f64 / 72.0 * dpi as f64, p.height().value as f64 / 72.0 * dpi as f64))).collect::<ApiResult<_>>()?;
    // Known before the first file is written.
    if let Some(i) = sizes.iter().position(|(w, h)| w * h > MAX_PIXELS || w.max(*h) > 30_000.0) {
        return Err(ApiError::with_code(format!("Page {} is too large for {dpi} DPI. Choose a lower resolution", pages[i] + 1), "too_large"));
    }
    for (i, &n) in pages.iter().enumerate() {
        let (w, h) = (sizes[i].0.round().max(1.0) as Pixels, sizes[i].1.round().max(1.0) as Pixels);
        let cfg = PdfRenderConfig::new().set_fixed_size(w, h).render_form_data(true).render_annotations(true);
        take(i, page(n)?.render_with_config(&cfg).and_then(|b| b.as_image()).map_err(fail)?)?;
    }
    Ok(())
}

pub fn jpeg_data_url(img: &DynamicImage, quality: u8) -> Result<String, String> {
    let mut buf = Vec::new();
    JpegEncoder::new_with_quality(&mut buf, quality)
        .encode_image(&DynamicImage::ImageRgb8(img.to_rgb8()))
        .map_err(|e| e.to_string())?;
    Ok(format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(buf)))
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThumbReady {
    pub source_id: String,
    pub page_index: u32,
    pub data_url: String,
}

pub struct ThumbJob {
    pub source_id: String,
    pub bytes: std::sync::Arc<Vec<u8>>,
    pub password: Option<String>,
    pub page_count: u32,
}

/// Renders thumbnails for every page of every job on the rayon pool, calling `emit` as each
/// one finishes. Pages are split into chunks so each worker opens its own document handle.
/// Stops early when `abort` is set.
pub fn render_thumbnails<F>(jobs: &[ThumbJob], width_px: u32, abort: &AtomicBool, emit: F)
where
    F: Fn(ThumbReady) + Sync,
{
    const CHUNK: u32 = 6;
    let tasks: Vec<(&ThumbJob, u32, u32)> = jobs
        .iter()
        .flat_map(|j| (0..j.page_count).step_by(CHUNK as usize).map(move |s| (j, s, (s + CHUNK).min(j.page_count))))
        .collect();
    let Ok(pdfium) = pdfium() else { return };
    tasks.par_iter().for_each(|(job, start, end)| {
        if abort.load(Ordering::Relaxed) {
            return;
        }
        let Ok(doc) = pdfium.load_pdf_from_byte_slice(&job.bytes, job.password.as_deref()) else { return };
        let cfg = PdfRenderConfig::new().set_target_width(width_px as Pixels).set_maximum_height((width_px * 2) as Pixels);
        for i in *start..*end {
            if abort.load(Ordering::Relaxed) {
                return;
            }
            let Ok(page) = doc.pages().get(i as PdfPageIndex) else { continue };
            let Ok(img) = page.render_with_config(&cfg).and_then(|b| b.as_image()) else { continue };
            if let Ok(data_url) = jpeg_data_url(&img, 78) {
                emit(ThumbReady { source_id: job.source_id.clone(), page_index: i, data_url });
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes_of(mut doc: lopdf::Document) -> Vec<u8> {
        let mut buf = Vec::new();
        doc.save_to(&mut buf).unwrap();
        buf
    }

    /// Exercises the real pdfium library when `src-tauri/resources/` has one.
    #[test]
    fn pdfium_inspects_and_streams_thumbnails() {
        if !init(None) {
            eprintln!("pdfium not available; skipping");
            return;
        }
        let text = bytes_of(crate::pdf::testutil::text_pdf(&["Hello", "World"]));
        let pages = inspect_pages(&text, None).unwrap();
        assert_eq!(pages.len(), 2);
        assert!(pages[0].has_text);
        assert_eq!(pages[0].paper, "Letter");

        let scan = bytes_of(crate::pdf::testutil::image_pdf(64, 64, 500.0));
        let jobs = vec![
            ThumbJob { source_id: "t".into(), bytes: std::sync::Arc::new(text.clone()), password: None, page_count: 2 },
            ThumbJob { source_id: "s".into(), bytes: std::sync::Arc::new(scan), password: None, page_count: 1 },
        ];
        let got = std::sync::Mutex::new(Vec::new());
        render_thumbnails(&jobs, 200, &AtomicBool::new(false), |t| got.lock().unwrap().push((t.source_id, t.page_index, t.data_url)));
        let got = got.into_inner().unwrap();
        assert_eq!(got.len(), 3);
        assert!(got.iter().all(|(_, _, u)| u.starts_with("data:image/jpeg;base64,")));

        let img = render_page(&text, None, 0, 400, 90).unwrap();
        assert_eq!(img.width(), 400, "output width honours the request after rotation");
        assert!(img.width() > img.height(), "rotated Letter page renders landscape: {}x{}", img.width(), img.height());
    }

    /// End-to-end OCR (downloads the ocrs models once): `cargo test -- --ignored ocr_reads`
    #[test]
    #[ignore]
    fn ocr_reads_rendered_text() {
        assert!(init(None), "pdfium required");
        crate::pdf::ocr::ensure_models(crate::pdf::ocr::OcrLanguage::English, &|_, _, _| {}).unwrap();
        // Real Helvetica metrics: drop the fixture's uniform test widths.
        let mut doc = crate::pdf::testutil::text_pdf_at("INVOICE 2024", 72.0, 600.0, 48.0);
        for o in doc.objects.values_mut() {
            if let lopdf::Object::Dictionary(d) = o {
                d.remove(b"Widths");
                d.remove(b"FirstChar");
            }
        }
        let bytes = bytes_of(doc);
        let img = render_page(&bytes, None, 0, 1700, 0).unwrap();
        if let Ok(p) = std::env::var("OCR_DEBUG_PNG") {
            img.save(p).unwrap();
        }
        let r = crate::pdf::ocr::recognize(&img, crate::pdf::ocr::OcrLanguage::English).unwrap();
        eprintln!("OCR: {:?}", r.text);
        assert!(r.text.contains("INVOICE"), "{}", r.text);
        let w = r.words.iter().find(|w| w.text.contains("INVOICE")).unwrap();
        assert!(w.rect.x > 0.05 && w.rect.x < 0.2 && w.rect.y > 0.15 && w.rect.y < 0.3, "{:?}", w.rect);
    }

    /// German OCR end to end (downloads the Latin model once):
    /// `cargo test --release -- --ignored ocr_reads_german`
    #[test]
    #[ignore]
    fn ocr_reads_german_and_keeps_it_searchable() {
        use crate::pdf::ocr::{self, OcrLanguage};
        assert!(init(None), "pdfium required");
        ocr::ensure_models(OcrLanguage::Latin, &|_, _, _| {}).unwrap();
        let lines = ["Sehr geehrte Frau Müller,", "Größe: 3 Stück à 14,50 €", "Mit freundlichen Grüßen", "ÖFFNUNGSZEITEN Hauptstraße"];
        // Helvetica with WinAnsiEncoding and its real metrics.
        let mut doc = crate::pdf::testutil::text_pdf_at("x", 72.0, 600.0, 30.0);
        for o in doc.objects.values_mut() {
            if let lopdf::Object::Dictionary(d) = o {
                if d.get(b"Type").and_then(|t| t.as_name()).ok() == Some(b"Font".as_slice()) {
                    d.remove(b"Widths");
                    d.remove(b"FirstChar");
                    d.set("Encoding", "WinAnsiEncoding");
                }
            }
        }
        let font = doc
            .objects
            .iter()
            .find(|(_, o)| o.as_dict().ok().and_then(|d| d.get(b"Type").ok()).and_then(|t| t.as_name().ok()) == Some(b"Font".as_slice()))
            .map(|(id, _)| *id)
            .unwrap();
        let page = *doc.get_pages().get(&1).unwrap();
        let name = String::from_utf8(crate::pdf::content::page_resources(&doc, page).get(b"Font").unwrap().as_dict().unwrap().iter().find(|(_, v)| v.as_reference().ok() == Some(font)).unwrap().0.clone()).unwrap();
        let mut content = Vec::new();
        for (i, l) in lines.iter().enumerate() {
            content.extend_from_slice(format!("BT /{name} 30 Tf 72 {} Td (", 700 - 60 * i).as_bytes());
            content.extend(l.chars().map(|c| if c == '€' { 0x80 } else { c as u32 as u8 }));
            content.extend_from_slice(b") Tj ET\n");
        }
        doc.change_page_content(page, content).unwrap();
        let img = render_page(&bytes_of(doc), None, 0, 2000, 0).unwrap();

        let r = ocr::recognize(&img, OcrLanguage::Latin).unwrap();
        eprintln!("OCR (Latin): {:?}", r.text);
        for l in lines {
            assert!(r.text.contains(l), "missing {l:?} in {:?}", r.text);
        }
        let w = r.words.iter().find(|w| w.text == "Grüßen").expect("word box for Grüßen");
        assert!(w.rect.x > 0.3 && w.rect.x < 0.6 && w.rect.y > 0.2 && w.rect.y < 0.35, "{:?}", w.rect);

        // The invisible text layer keeps umlauts, ß and € searchable.
        let mut scan = crate::pdf::testutil::image_pdf(40, 40, 144.0);
        let scan_page = *scan.get_pages().get(&1).unwrap();
        let bbox = crate::pdf::content::page_box(&scan, scan_page);
        let f = ocr::ocr_font(&mut scan);
        ocr::inject_text_layer(&mut scan, scan_page, f, &bbox, 0, &r.words, &[]).unwrap();
        // Extract with pdfium, which decodes the font encoding like a PDF viewer does.
        let saved = bytes_of(scan);
        if let Ok(p) = std::env::var("OCR_DEBUG_PDF") {
            std::fs::write(p, &saved).unwrap();
        }
        let pdf = pdfium().unwrap().load_pdf_from_byte_slice(&saved, None).unwrap();
        let text = pdf.pages().get(0).unwrap().text().unwrap().all();
        for word in ["Müller,", "Größe:", "Stück", "€", "Grüßen", "Hauptstraße"] {
            assert!(text.contains(word), "{word:?} not searchable in {text:?}");
        }
    }

    #[test]
    fn paper_names() {
        assert_eq!(paper_name(595.0, 842.0), "A4");
        assert_eq!(paper_name(792.0, 612.0), "Letter");
        assert_eq!(paper_name(500.0, 500.0), "Custom");
    }
}

#[cfg(test)]
mod search_tests {
    #[test]
    fn resource_dir_is_searched_first() {
        let res = std::path::Path::new("/opt/app-res");
        let dirs = super::search_dirs(Some(res));
        let skip = usize::from(std::env::var_os("PDFIUM_DYNAMIC_LIB_PATH").is_some());
        assert_eq!(dirs[skip], res.join("resources"));
        assert_eq!(dirs[skip + 1], res);
        let exe_dir = std::env::current_exe().unwrap().parent().unwrap().to_path_buf();
        let pos = |p: &std::path::Path| dirs.iter().position(|d| d == p).unwrap();
        assert!(pos(&exe_dir) > skip + 1);
        assert!(pos(&exe_dir) < pos(&std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources")));
    }
}
