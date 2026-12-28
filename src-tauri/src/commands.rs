//! Tauri IPC commands. Long-running work runs on blocking threads / rayon and reports
//! through events: `pdf://thumb-ready`, `pdf://thumbs-done`, `pdf://export-progress`,
//! `pdf://ocr-model`, `pdf://compare-progress`.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use lopdf::{Document, EncryptionState, EncryptionVersion, Permissions, SaveOptions};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, State};

use crate::desktop;
use crate::error::{ApiError, ApiResult};
use crate::office;
use crate::pdf::assembler::{self, PageSpec};
use crate::pdf::compare;
use crate::pdf::content;
use crate::pdf::covered::{self, CoveredPage};
use crate::pdf::compressor::{self, CompressOptions, CompressStats};
use crate::pdf::forms;
use crate::pdf::geom::{norm_rect_to_user, NormRect, Rect};
use crate::pdf::metadata::{self, MetadataFields, MetadataReport};
use crate::pdf::numbering::{self, PageNumbers};
use crate::pdf::overlay::{self, OverlayItem, SignatureImage};
use crate::pdf::outline::{self, Bookmark};
use crate::pdf::picture::{self, PictureLayout};
use crate::pdf::ocr::{self, OcrLanguage, OcrPageResult};
use crate::pdf::markup::{self, RedactStyle};
use crate::pdf::redactor::{self, RedactStats};
use crate::pdf::renderer::{self, PageInfo, ThumbJob};
use crate::pdf::search;
use crate::pdf::side_by_side::{self, Labels, Sheet};
use crate::pdf::stamp::{self, Stamp};
use crate::pdf::textfont;
use crate::project::{self, Problem, Project, Reason, SaveJob};
use crate::report;
use crate::suite;

pub struct Source {
    pub path: PathBuf,
    pub bytes: Arc<Vec<u8>>,
    pub password: Option<String>,
    pub doc: Arc<Document>,
    pub info: SourceInfo,
    /// For photos and scans: how they were put on their page. `bytes` is the PDF made of them.
    pub layout: Option<PictureLayout>,
    /// SHA-256 of the file, once it is needed.
    hash: OnceLock<String>,
}

impl Source {
    fn file_hash(&self) -> &str {
        self.hash.get_or_init(|| project::hash(&self.bytes))
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceInfo {
    pub id: String,
    pub name: String,
    pub path: String,
    pub size: u64,
    pub color: usize,
    pub pages: Vec<PageInfo>,
    pub metadata: MetadataReport,
    pub bookmarks: Vec<Bookmark>,
    /// A photo or scan that became a page.
    pub picture: bool,
    /// An empty page made here, without a file.
    pub blank: bool,
}

#[derive(Default)]
pub struct AppState {
    sources: Mutex<HashMap<String, Arc<Source>>>,
    thumb_aborts: Mutex<Vec<Arc<AtomicBool>>>,
    export_abort: Arc<AtomicBool>,
    next_color: AtomicUsize,
    /// Files opened only for comparing. They are not part of the workspace.
    compared: Mutex<HashMap<String, Arc<Source>>>,
    compare_abort: Mutex<Arc<AtomicBool>>,
    /// First file of the last export.
    last_output: Mutex<Option<PathBuf>>,
    /// The last comparison saved as a PDF.
    last_comparison: Mutex<Option<PathBuf>>,
    /// Pictures of the last export, the only files that are sent to other apps.
    pictures: Mutex<Vec<PathBuf>>,
}

impl AppState {
    fn source(&self, id: &str) -> ApiResult<Arc<Source>> {
        let find = |files: &Mutex<HashMap<String, Arc<Source>>>| files.lock().unwrap().get(id).cloned();
        find(&self.sources)
            .or_else(|| find(&self.compared))
            .ok_or_else(|| ApiError::with_code(format!("Unknown document {id}"), "not_found"))
    }
}

impl AppState {
    fn keep_output(&self, report: &ExportReport) {
        *self.last_output.lock().unwrap() = report.outputs.first().map(|o| PathBuf::from(&o.path));
    }
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> ApiResult<T> + Send + 'static) -> ApiResult<T> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| ApiError::new(e.to_string()))?
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineStatus {
    pdfium: bool,
    pdfium_error: Option<String>,
    /// Whether each recognizer's models are cached.
    ocr_models: OcrModelsReady,
    models_dir: String,
}

#[derive(Serialize)]
pub struct OcrModelsReady {
    english: bool,
    latin: bool,
}

#[tauri::command]
pub fn engine_status() -> EngineStatus {
    let p = renderer::pdfium();
    EngineStatus {
        pdfium: p.is_ok(),
        pdfium_error: p.err(),
        ocr_models: OcrModelsReady { english: ocr::models_ready(OcrLanguage::English), latin: ocr::models_ready(OcrLanguage::Latin) },
        models_dir: ocr::models_dir().display().to_string(),
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenFailure {
    path: String,
    message: String,
    code: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenResult {
    sources: Vec<SourceInfo>,
    failed: Vec<OpenFailure>,
}

fn open_one(path: &Path, password: Option<&str>, color: usize) -> ApiResult<Source> {
    let bytes = std::fs::read(path)?;
    let doc = assembler::load_document(&bytes, password).map_err(|e| {
        let msg = e.to_string();
        if msg.to_lowercase().contains("password") || msg.to_lowercase().contains("decrypt") {
            ApiError::with_code("This PDF is password protected", "password")
        } else {
            ApiError::new(format!("Not a readable PDF: {msg}"))
        }
    })?;
    let size = bytes.len() as u64;
    Ok(source(path, bytes, size, doc, password, color, None))
}

/// Opens a PDF, a photo or scan as a page, or the PDF made of a Word, Excel or PowerPoint file.
fn open_file(path: &Path, password: Option<&str>, color: usize, layout: PictureLayout) -> ApiResult<Source> {
    let named = path.extension().is_some_and(|e| picture::EXTENSIONS.iter().any(|x| e.eq_ignore_ascii_case(x)));
    if office::is_office(path) {
        let file = std::fs::read(path)?;
        let bytes = office::to_pdf(path)?;
        let doc = assembler::load_document(&bytes, None).map_err(|e| ApiError::new(format!("Not a readable PDF: {e}")))?;
        let src = source(path, bytes, file.len() as u64, doc, None, color, None);
        let _ = src.hash.set(project::hash(&file));
        return Ok(src);
    }
    if !named {
        return open_one(path, password, color);
    }
    let file = std::fs::read(path)?;
    if !picture::is_picture(&file) {
        return Err(ApiError::new("Not a readable picture"));
    }
    let mut doc = picture::to_pdf(&file, layout).map_err(ApiError::new)?;
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes)?;
    let src = source(path, bytes, file.len() as u64, doc, None, color, Some(layout));
    let _ = src.hash.set(project::hash(&file));
    Ok(src)
}

fn source(path: &Path, bytes: Vec<u8>, size: u64, doc: Document, password: Option<&str>, color: usize, layout: Option<PictureLayout>) -> Source {
    let pages = match renderer::inspect_pages(&bytes, password) {
        Ok(p) => p,
        Err(_) => renderer::inspect_pages_lopdf(&doc),
    };
    let info = SourceInfo {
        id: uuid::Uuid::new_v4().to_string(),
        name: path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
        path: path.display().to_string(),
        size,
        color,
        pages,
        metadata: metadata::inspect(&doc),
        bookmarks: outline::read(&doc),
        picture: layout.is_some(),
        blank: false,
    };
    Source { path: path.to_path_buf(), bytes: Arc::new(bytes), password: password.map(String::from), doc: Arc::new(doc), info, layout, hash: OnceLock::new() }
}

/// An empty page of the given size in points. It counts as a file, but there is none.
fn blank_source(width: f32, height: f32, color: usize) -> ApiResult<Source> {
    let side = |v: f32| if v.is_finite() { v.clamp(3.0, 14400.0) } else { 595.0 };
    let mut doc = assembler::blank_pdf(side(width), side(height));
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes)?;
    let mut src = source(Path::new(""), bytes, 0, doc, None, color, None);
    src.info.blank = true;
    // There is nothing on it to recognize.
    src.info.pages.iter_mut().for_each(|p| p.has_text = true);
    Ok(src)
}

/// Adds an empty page as a file of its own.
#[tauri::command]
pub async fn add_blank_page(app: AppHandle, state: State<'_, AppState>, width_pt: f32, height_pt: f32, thumb_width: Option<u32>) -> ApiResult<SourceInfo> {
    let color = state.next_color.fetch_add(1, Ordering::Relaxed);
    let src = blocking(move || blank_source(width_pt, height_pt, color)).await?;
    let info = src.info.clone();
    add_sources(app, &state, vec![Arc::new(src)], thumb_width);
    Ok(info)
}

/// Opens PDFs and pictures, returns their page inventory immediately and streams thumbnails
/// afterwards.
#[tauri::command]
pub async fn open_files(app: AppHandle, state: State<'_, AppState>, paths: Vec<String>, password: Option<String>, layout: Option<PictureLayout>, thumb_width: Option<u32>) -> ApiResult<OpenResult> {
    let base_color = state.next_color.fetch_add(paths.len(), Ordering::Relaxed);
    let opened: Vec<(String, ApiResult<Source>)> = blocking(move || {
        use rayon::prelude::*;
        let open = |i: usize| open_file(Path::new(&paths[i]), password.as_deref(), base_color + i, layout.unwrap_or_default());
        // An office program takes a while: one file after the other, and not on the threads that draw pages.
        let (slow, fast): (Vec<usize>, Vec<usize>) = (0..paths.len()).partition(|i| office::is_office(Path::new(&paths[*i])));
        let mut opened: Vec<_> = fast.into_par_iter().map(|i| (i, open(i))).collect();
        opened.extend(slow.into_iter().map(|i| (i, open(i))));
        opened.sort_by_key(|(i, _)| *i);
        Ok(opened.into_iter().map(|(i, r)| (paths[i].clone(), r)).collect())
    })
    .await?;

    let mut result = OpenResult { sources: vec![], failed: vec![] };
    let mut added = Vec::new();
    for (path, r) in opened {
        match r {
            Ok(src) => {
                result.sources.push(src.info.clone());
                added.push(Arc::new(src));
            }
            Err(e) => result.failed.push(OpenFailure { path, message: e.message, code: e.code }),
        }
    }
    add_sources(app, &state, added, thumb_width);
    Ok(result)
}

/// Puts sources into the workspace, in place of any with the same id, and streams their
/// thumbnails.
fn add_sources(app: AppHandle, state: &AppState, added: Vec<Arc<Source>>, thumb_width: Option<u32>) {
    let jobs: Vec<ThumbJob> = added
        .iter()
        .map(|src| ThumbJob { source_id: src.info.id.clone(), bytes: src.bytes.clone(), password: src.password.clone(), page_count: src.info.pages.len() as u32 })
        .collect();
    state.sources.lock().unwrap().extend(added.into_iter().map(|s| (s.info.id.clone(), s)));
    if jobs.is_empty() || renderer::pdfium().is_err() {
        return;
    }
    let abort = Arc::new(AtomicBool::new(false));
    state.thumb_aborts.lock().unwrap().push(abort.clone());
    let width = thumb_width.unwrap_or(240).clamp(64, 800);
    std::thread::spawn(move || {
        renderer::render_thumbnails(&jobs, width, &abort, |t| {
            let _ = app.emit("pdf://thumb-ready", t);
        });
        let ids: Vec<String> = jobs.iter().map(|j| j.source_id.clone()).collect();
        let _ = app.emit("pdf://thumbs-done", ids);
    });
}

/// Puts open pictures on pages of another size, keeping their ids. The caller names only
/// pictures nothing has been drawn on: boxes would no longer cover the same place.
#[tauri::command]
pub async fn relayout_pictures(app: AppHandle, state: State<'_, AppState>, source_ids: Vec<String>, layout: PictureLayout, thumb_width: Option<u32>) -> ApiResult<Vec<SourceInfo>> {
    let old: Vec<Arc<Source>> = source_ids.iter().map(|id| state.source(id)).collect::<ApiResult<_>>()?;
    let new = blocking(move || {
        use rayon::prelude::*;
        old.par_iter().filter(|s| s.layout.is_some()).map(|s| relayout(s, layout)).collect::<ApiResult<Vec<_>>>()
    })
    .await?;
    let infos = new.iter().map(|s| s.info.clone()).collect();
    add_sources(app, &state, new.into_iter().map(Arc::new).collect(), thumb_width);
    Ok(infos)
}

fn relayout(old: &Source, layout: PictureLayout) -> ApiResult<Source> {
    let mut new = open_file(&old.path, None, old.info.color, layout)?;
    new.info.id = old.info.id.clone();
    Ok(new)
}

/// Aborts in-flight thumbnail rendering.
#[tauri::command]
pub fn cancel_thumbnails(state: State<'_, AppState>) {
    for a in state.thumb_aborts.lock().unwrap().drain(..) {
        a.store(true, Ordering::Relaxed);
    }
}

#[tauri::command]
pub fn clear_workspace(state: State<'_, AppState>) {
    cancel_thumbnails(state.clone());
    state.sources.lock().unwrap().clear();
}

#[tauri::command]
pub fn close_source(state: State<'_, AppState>, id: String) {
    state.sources.lock().unwrap().remove(&id);
}

/// Renders one page for the high-DPI viewer as a JPEG data URL.
#[tauri::command]
pub async fn render_page(state: State<'_, AppState>, source_id: String, page_index: u32, width_px: u32, rotation: i32) -> ApiResult<String> {
    let src = state.source(&source_id)?;
    blocking(move || {
        let img = renderer::render_page(&src.bytes, src.password.as_deref(), page_index, width_px, rotation).map_err(|e| ApiError::with_code(e, "render"))?;
        renderer::jpeg_data_url(&img, 90).map_err(ApiError::new)
    })
    .await
}

#[tauri::command]
pub fn get_metadata(state: State<'_, AppState>, source_id: String) -> ApiResult<MetadataReport> {
    Ok(state.source(&source_id)?.info.metadata.clone())
}

/// `<dir>/<stem>-anvil.pdf`, or `-anvil-2`, `-anvil-3`… when taken.
#[tauri::command]
pub fn suggest_output_path(source_path: String) -> String {
    let p = Path::new(&source_path);
    let dir = p.parent().map(Path::to_path_buf).unwrap_or_default();
    let stem = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "document".into());
    (1..1000)
        .map(|n| dir.join(if n == 1 { format!("{stem}-anvil.pdf") } else { format!("{stem}-anvil-{n}.pdf") }))
        .find(|c| !c.exists())
        .unwrap_or_else(|| dir.join(format!("{stem}-anvil.pdf")))
        .display()
        .to_string()
}

fn emit_model_progress(app: &AppHandle) -> impl Fn(&str, u64, Option<u64>) + '_ {
    move |model, done, total| {
        let _ = app.emit("pdf://ocr-model", serde_json::json!({ "model": model, "done": done, "total": total }));
    }
}

#[tauri::command]
pub async fn download_ocr_models(app: AppHandle, language: Option<OcrLanguage>) -> ApiResult<bool> {
    blocking(move || {
        ocr::ensure_models(language.unwrap_or_default(), &emit_model_progress(&app)).map_err(|e| ApiError::with_code(e, "ocr_models"))?;
        Ok(true)
    })
    .await
}

/// Runs OCR on one source page (rendered at ~300 DPI) for the OCR inspector.
#[tauri::command]
pub async fn ocr_page(
    app: AppHandle,
    state: State<'_, AppState>,
    source_id: String,
    page_index: u32,
    language: Option<OcrLanguage>,
) -> ApiResult<OcrPageResult> {
    let src = state.source(&source_id)?;
    let language = language.unwrap_or_default();
    blocking(move || {
        ocr::ensure_models(language, &emit_model_progress(&app)).map_err(|e| ApiError::with_code(e, "ocr_models"))?;
        ocr_source_page(&src, page_index, language)
    })
    .await
}

fn ocr_source_page(src: &Source, page_index: u32, language: OcrLanguage) -> ApiResult<OcrPageResult> {
    let page = src.info.pages.get(page_index as usize).ok_or_else(|| ApiError::new("page out of range"))?;
    let width = ((page.width_pt / 72.0 * 300.0) as u32).clamp(600, 3000);
    let img = renderer::render_page(&src.bytes, src.password.as_deref(), page_index, width, 0).map_err(|e| ApiError::with_code(e, "render"))?;
    ocr::recognize(&img, language).map_err(|e| ApiError::with_code(e, "ocr"))
}

/// A source page to search, with its OCR result when it has one.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FindTarget {
    source_id: String,
    page_index: u32,
    #[serde(default)]
    ocr_words: Option<Vec<ocr::OcrWord>>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FoundPage {
    source_id: String,
    page_index: u32,
    searchable: bool,
    matches: Vec<search::Match>,
}

/// Finds text on source pages, for turning into redaction boxes. Changes nothing itself.
#[tauri::command]
pub async fn find_text(state: State<'_, AppState>, targets: Vec<FindTarget>, query: search::Query, fields: Option<HashMap<String, forms::Values>>) -> ApiResult<Vec<FoundPage>> {
    let mut groups: Vec<(Arc<Source>, Vec<FindTarget>)> = Vec::new();
    for t in targets {
        match groups.iter_mut().find(|(s, _)| s.info.id == t.source_id) {
            Some((_, g)) => g.push(t),
            None => groups.push((state.source(&t.source_id)?, vec![t])),
        }
    }
    blocking(move || {
        let none = forms::Values::new();
        for (src, _) in groups.iter_mut().filter(|(s, _)| forms::has_form(&s.doc)) {
            *src = Arc::new(searchable_form(src, fields.as_ref().and_then(|f| f.get(&src.info.id)).unwrap_or(&none))?);
        }
        find_in_sources(groups, &query)
    })
    .await
}

/// A copy of a source whose form is page text, because a search does not see into form fields.
fn searchable_form(src: &Source, values: &forms::Values) -> ApiResult<Source> {
    let mut doc = (*src.doc).clone();
    forms::fill(&mut doc, values);
    forms::flatten(&mut doc).map_err(ApiError::new)?;
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes)?;
    Ok(Source { path: src.path.clone(), bytes: Arc::new(bytes), password: None, doc: Arc::new(doc), info: src.info.clone(), layout: src.layout, hash: OnceLock::new() })
}

fn find_in_sources(groups: Vec<(Arc<Source>, Vec<FindTarget>)>, query: &search::Query) -> ApiResult<Vec<FoundPage>> {
    let mut out = Vec::new();
    for (src, targets) in groups {
        let ids = src.doc.get_pages();
        let pages = targets
            .iter()
            .map(|t| {
                let id = *ids.get(&(t.page_index + 1)).ok_or_else(|| ApiError::new("page out of range"))?;
                Ok(search::SearchPage {
                    index: t.page_index,
                    bbox: content::page_box(&src.doc, id),
                    rotation: content::page_rotation(&src.doc, id),
                    words: t.ocr_words.as_deref(),
                })
            })
            .collect::<ApiResult<Vec<_>>>()?;
        let found = search::search_pages(&src.bytes, src.password.as_deref(), &pages, query).map_err(|e| ApiError::with_code(e, "search"))?;
        out.extend(targets.iter().zip(found).map(|(t, f)| FoundPage {
            source_id: t.source_id.clone(),
            page_index: t.page_index,
            searchable: f.searchable || src.info.blank,
            matches: f.matches,
        }));
    }
    Ok(out)
}

/// Opens a PDF for comparing only.
#[tauri::command]
pub async fn open_compared(state: State<'_, AppState>, path: String, password: Option<String>) -> ApiResult<SourceInfo> {
    let src = blocking(move || open_one(Path::new(&path), password.as_deref(), 0)).await?;
    let info = src.info.clone();
    state.compared.lock().unwrap().insert(info.id.clone(), Arc::new(src));
    Ok(info)
}

/// Compares two open documents as they are in their files. A running comparison is stopped.
#[tauri::command]
pub async fn compare_pdfs(app: AppHandle, state: State<'_, AppState>, before: String, after: String) -> ApiResult<compare::Report> {
    let (a, b) = (state.source(&before)?, state.source(&after)?);
    let abort = Arc::new(AtomicBool::new(false));
    std::mem::replace(&mut *state.compare_abort.lock().unwrap(), abort.clone()).store(true, Ordering::Relaxed);
    blocking(move || {
        let progress = |stage: &str, current: usize, total: usize| {
            if !abort.load(Ordering::Relaxed) {
                let _ = app.emit("pdf://compare-progress", serde_json::json!({ "stage": stage, "current": current, "total": total }));
            }
        };
        compare_sources(&a, &b, &progress, &abort)
    })
    .await
}

fn compare_sources(a: &Source, b: &Source, progress: &(dyn Fn(&str, usize, usize) + Sync), abort: &AtomicBool) -> ApiResult<compare::Report> {
    fn side(s: &Source) -> compare::Side<'_> {
        let pages = s.doc.get_pages().into_values().map(|p| (content::page_box(&s.doc, p), content::page_rotation(&s.doc, p))).collect();
        compare::Side { bytes: &s.bytes, password: s.password.as_deref(), pages }
    }
    compare::compare(&side(a), &side(b), progress, abort).map_err(|e| if compare::is_cancelled(&e) { ApiError::cancelled() } else { ApiError::with_code(e, "compare") })
}

#[tauri::command]
pub fn cancel_compare(state: State<'_, AppState>) {
    state.compare_abort.lock().unwrap().store(true, Ordering::Relaxed);
}

/// Stops comparing and forgets the files opened for it.
#[tauri::command]
pub fn close_compared(state: State<'_, AppState>) {
    cancel_compare(state.clone());
    state.compared.lock().unwrap().clear();
}

/// Saves the shown part of a comparison as a PDF with both versions side by side.
#[tauri::command]
pub async fn save_comparison(state: State<'_, AppState>, before: String, after: String, sheets: Vec<Sheet>, labels: Labels, path: String, overwrite: bool) -> ApiResult<()> {
    let (a, b) = (state.source(&before)?, state.source(&after)?);
    let mut open: Vec<PathBuf> = Vec::new();
    for files in [&state.sources, &state.compared] {
        open.extend(files.lock().unwrap().values().map(|s| s.path.clone()));
    }
    let path = PathBuf::from(path);
    let saved = path.clone();
    blocking(move || {
        if path.canonicalize().is_ok_and(|p| open.iter().any(|o| o.canonicalize().is_ok_and(|o| o == p))) {
            return Err(ApiError::with_code(format!("Refusing to overwrite the source file {}", path.display()), "source_overwrite"));
        }
        let [a, b] = [&a, &b].map(|s| side_by_side::Side { name: &s.info.name, doc: &s.doc });
        let mut doc = side_by_side::build(&a, &b, &sheets, &labels).map_err(ApiError::new)?;
        let mut bytes = Vec::new();
        doc.save_with_options(&mut bytes, SaveOptions::builder().use_object_streams(true).use_xref_streams(true).build())?;
        write_file(&path, &bytes, overwrite)
    })
    .await?;
    *state.last_comparison.lock().unwrap() = Some(saved);
    Ok(())
}

/// Shows the last saved comparison in the file manager.
#[tauri::command]
pub async fn reveal_comparison(state: State<'_, AppState>) -> ApiResult<()> {
    let path = state.last_comparison.lock().unwrap().clone().ok_or_else(|| ApiError::new("Nothing has been exported yet"))?;
    blocking(move || desktop::reveal(&path)).await
}

/// Writes a finished file in one go, so that a failure leaves nothing half done behind.
fn write_file(path: &Path, bytes: &[u8], overwrite: bool) -> ApiResult<()> {
    let tmp = path.with_extension("pdf.anvil-tmp");
    let written = std::fs::write(&tmp, bytes).map_err(ApiError::from).and_then(|_| {
        if path.exists() && !overwrite {
            return Err(ApiError::with_code(format!("{} already exists", path.display()), "exists"));
        }
        Ok(std::fs::rename(&tmp, path)?)
    });
    written.inspect_err(|_| drop(std::fs::remove_file(&tmp)))
}

/// The form fields of a document that can be filled.
#[tauri::command]
pub async fn list_fields(state: State<'_, AppState>, source_id: String) -> ApiResult<Vec<forms::FormField>> {
    let src = state.source(&source_id)?;
    blocking(move || Ok(forms::list(&src.doc))).await
}

/// Renders a page as `render_page` does, with new values in its form fields.
#[tauri::command]
pub async fn render_filled_page(state: State<'_, AppState>, source_id: String, page_index: u32, width_px: u32, rotation: i32, values: forms::Values) -> ApiResult<String> {
    let src = state.source(&source_id)?;
    blocking(move || {
        let (filled, _) = fill_source(&src, &values)?;
        let img = renderer::render_page(&filled.bytes, None, page_index, width_px, rotation).map_err(|e| ApiError::with_code(e, "render"))?;
        renderer::jpeg_data_url(&img, 90).map_err(ApiError::new)
    })
    .await
}

/// A copy of a source with its form filled in, and warnings about values that do not fit.
fn fill_source(src: &Source, values: &forms::Values) -> ApiResult<(Source, Vec<String>)> {
    let mut doc = (*src.doc).clone();
    let warnings = forms::fill(&mut doc, values);
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes)?;
    Ok((Source { path: src.path.clone(), bytes: Arc::new(bytes), password: None, doc: Arc::new(doc), info: src.info.clone(), layout: src.layout, hash: OnceLock::new() }, warnings))
}

/// Reads a PNG or JPEG to use as a signature, optionally with its paper made transparent.
#[tauri::command]
pub async fn import_signature(path: String, clear_background: bool) -> ApiResult<SignatureImage> {
    const LIMIT: u64 = 50 << 20;
    blocking(move || {
        if std::fs::metadata(&path)?.len() > LIMIT {
            return Err(ApiError::new("This picture is larger than 50 MB"));
        }
        overlay::read_signature(&std::fs::read(&path)?, clear_background).map_err(ApiError::new)
    })
    .await
}

/// The characters of a text that the built-in font cannot print.
#[tauri::command]
pub fn unsupported_chars(text: String) -> String {
    textfont::font().unsupported(&text)
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PasswordOptions {
    pub user: String,
    pub owner: String,
    pub allow_print: bool,
    pub allow_copy: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OutputMode {
    Merge,
    Split,
    Extract,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportJob {
    pub pages: Vec<PageSpec>,
    pub output_mode: OutputMode,
    /// Pages per file in split mode.
    #[serde(default = "one")]
    pub split_every: u32,
    pub output_path: String,
    #[serde(default)]
    pub overwrite: bool,
    pub compression: Option<CompressOptions>,
    /// Largest size of each file. Pictures are made coarser until it fits.
    #[serde(default)]
    pub max_bytes: Option<u64>,
    #[serde(default)]
    pub strip_metadata: bool,
    pub metadata: Option<MetadataFields>,
    #[serde(default)]
    pub auto_ocr: bool,
    /// Recognizer for pages OCR'd during export.
    #[serde(default)]
    pub ocr_language: OcrLanguage,
    #[serde(default)]
    pub strip_annotations: bool,
    #[serde(default)]
    pub clean_unused: bool,
    pub password: Option<PasswordOptions>,
    #[serde(default)]
    pub page_numbers: Option<PageNumbers>,
    #[serde(default)]
    pub stamp: Option<Stamp>,
    /// Signature pictures the pages' overlays refer to, as `data:` URLs by id.
    #[serde(default)]
    pub images: HashMap<String, String>,
    /// New form field values by source id.
    #[serde(default)]
    pub fields: HashMap<String, forms::Values>,
    /// Turn form fields into plain page content instead of keeping them fillable.
    #[serde(default)]
    pub flatten_forms: bool,
    /// Bookmarks of the output, their pages being places in `pages`.
    #[serde(default)]
    pub bookmarks: Vec<Bookmark>,
    /// What to do when a box covers something unreadable, so that the titles cannot be checked
    /// against it. Unanswered, the export stops with the code `bookmark_check`.
    #[serde(default)]
    pub unchecked_bookmarks: Option<UncheckedBookmarks>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum UncheckedBookmarks {
    Keep,
    Drop,
}

fn one() -> u32 {
    1
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OutputFile {
    path: String,
    bytes: u64,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportReport {
    outputs: Vec<OutputFile>,
    input_bytes: u64,
    output_bytes: u64,
    redaction: RedactStats,
    compression: Option<CompressStats>,
    ocr_pages: usize,
    ocr_words: usize,
    highlights: usize,
    /// Texts, marks and signatures written onto the pages.
    placed: usize,
    warnings: Vec<String>,
}

#[tauri::command]
pub fn cancel_export(state: State<'_, AppState>) {
    state.export_abort.store(true, Ordering::Relaxed);
}

/// Shows the last exported file in the file manager.
#[tauri::command]
pub async fn reveal_output(state: State<'_, AppState>) -> ApiResult<()> {
    let path = state.last_output.lock().unwrap().clone().ok_or_else(|| ApiError::new("Nothing has been exported yet"))?;
    blocking(move || desktop::reveal(&path)).await
}

/// Puts the computer to sleep, after the countdown in the window has run out.
#[tauri::command]
pub async fn sleep_now() -> ApiResult<()> {
    blocking(|| Ok(suite::sleep_now()?)).await
}

/// The text for "Copy error report". `files` are paths the error may name.
#[tauri::command]
pub async fn error_report(state: State<'_, AppState>, error: String, mut files: Vec<String>, context: std::collections::BTreeMap<String, String>) -> ApiResult<String> {
    for open in [&state.sources, &state.compared] {
        files.extend(open.lock().unwrap().values().map(|s| s.info.path.clone()).filter(|p| !p.is_empty()));
    }
    files.sort();
    files.dedup();
    blocking(move || Ok(report::build(&error, &files, &context, dirs::home_dir().as_deref()))).await
}

/// What is kept of the work: references to its files and what was done to their pages. Text
/// that is being redacted stays out.
fn describe(job: SaveJob, sources: &HashMap<String, Arc<Source>>) -> ApiResult<Project> {
    let files: Vec<&Arc<Source>> = job.files.iter().map(|f| sources.get(&f.source_id).ok_or_else(|| ApiError::with_code("A file is no longer open", "not_found"))).collect::<ApiResult<_>>()?;
    let mut project = project::new(&job, |i| {
        let src = files[i];
        project::FileRef { path: src.info.path.clone(), name: src.info.name.clone(), size: src.info.size, sha256: src.file_hash().into(), layout: src.layout, blank: src.info.blank.then(|| src.info.pages.first().map(|p| [p.width_pt, p.height_pt])).flatten(), pages: office::is_office(&src.path).then(|| office::fingerprint(&src.doc)), fields: Default::default() }
    });
    for (i, src) in files.iter().enumerate().filter(|(i, _)| !job.files[*i].fields.is_empty()) {
        project.keep_fields(i, &job.files[i].fields, &forms::list(&src.doc));
    }
    project.drop_covered_items();
    let covered = project.has_typed_texts().then(|| boxed_texts(&project, &files)).flatten();
    if let Some((texts, unread)) = covered {
        project.drop_typed_texts(|text| unread.is_some() || texts.found_in(text));
    }
    Ok(project)
}

/// The texts under the boxes of a project, and why they may be incomplete. `None` without boxes.
fn boxed_texts(project: &Project, files: &[&Arc<Source>]) -> Option<(covered::Covered, Option<String>)> {
    let specs: Vec<PageSpec> = project
        .pages
        .iter()
        .filter(|p| !p.redactions.is_empty())
        .map(|p| PageSpec { source_id: files[p.file].info.id.clone(), page_index: p.page_index, rotation: p.rotation, redactions: p.redactions.clone(), ..Default::default() })
        .collect();
    if specs.is_empty() {
        return None;
    }
    let docs: HashMap<String, &Document> = files.iter().map(|f| (f.info.id.clone(), f.doc.as_ref())).collect();
    Some(match assembler::assemble(&docs, &specs) {
        Ok((doc, pages)) => covered_texts(&doc, &pages, &specs),
        Err(e) => (covered::Covered::default(), Some(e)),
    })
}

fn sources_of(state: &AppState) -> HashMap<String, Arc<Source>> {
    state.sources.lock().unwrap().clone()
}

/// Notes the unfinished work, so that it can be offered after a crash or the next start.
#[tauri::command]
pub async fn save_unfinished(state: State<'_, AppState>, job: SaveJob) -> ApiResult<()> {
    let sources = sources_of(&state);
    blocking(move || project::write(&project::unfinished_path()?, &describe(job, &sources)?)).await
}

/// Saves the work to a project file and returns what was left out of it.
#[tauri::command]
pub async fn save_project(state: State<'_, AppState>, path: String, job: SaveJob) -> ApiResult<Vec<String>> {
    let sources = sources_of(&state);
    blocking(move || {
        let project = describe(job, &sources)?;
        project::write(Path::new(&path), &project)?;
        Ok(project.left_out)
    })
    .await
}

/// The unfinished work of the last time, if there is any.
#[tauri::command]
pub async fn find_unfinished() -> ApiResult<Option<project::Offer>> {
    blocking(|| Ok(project::offer(&project::previous_path()?))).await
}

/// Forgets the noted work: of this session, and of the last one if `previous`.
#[tauri::command]
pub async fn discard_unfinished(current: bool, previous: bool) -> ApiResult<()> {
    blocking(move || {
        for path in [current.then(project::unfinished_path), previous.then(project::previous_path)].into_iter().flatten() {
            project::remove(&path?)?;
        }
        Ok(())
    })
    .await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenedProject {
    /// Files that cannot be used. Unless the caller goes on without them, nothing is opened.
    problems: Vec<Problem>,
    /// By place in the project's files.
    sources: Vec<Option<SourceInfo>>,
    project: Option<Project>,
}

/// Opens a project file or, without a path, the unfinished work of the last time. A file that
/// is gone or no longer the same is reported, never used.
#[tauri::command]
pub async fn open_project(app: AppHandle, state: State<'_, AppState>, path: Option<String>, passwords: HashMap<usize, String>, without_problems: bool, thumb_width: Option<u32>) -> ApiResult<OpenedProject> {
    let first_color = state.next_color.load(Ordering::Relaxed);
    let (project, opened) = blocking(move || {
        let path = path.map(PathBuf::from).map_or_else(project::previous_path, Ok)?;
        let project = project::read(&path)?;
        let opened = open_project_files(&project, path.parent(), &passwords, first_color);
        Ok((project, opened))
    })
    .await?;
    let problems: Vec<Problem> = opened.iter().filter_map(|r| r.as_ref().err().cloned()).collect();
    if !problems.is_empty() && !without_problems {
        return Ok(OpenedProject { problems, sources: vec![], project: None });
    }
    state.next_color.fetch_add(opened.len(), Ordering::Relaxed);
    let opened: Vec<Option<Arc<Source>>> = opened.into_iter().map(|r| r.ok().map(Arc::new)).collect();
    let sources = opened.iter().map(|s| s.as_ref().map(|s| s.info.clone())).collect();
    add_sources(app, &state, opened.into_iter().flatten().collect(), thumb_width);
    Ok(OpenedProject { problems, sources, project: Some(project) })
}

fn open_project_files(project: &Project, folder: Option<&Path>, passwords: &HashMap<usize, String>, first_color: usize) -> Vec<Result<Source, Problem>> {
    project
        .files
        .iter()
        .enumerate()
        .map(|(i, file)| {
            let problem = |reason| Problem { file: i, name: file.name.clone(), path: file.path.clone(), reason };
            if let Some([w, h]) = file.blank {
                return blank_source(w, h, first_color + i).map_err(|_| problem(Reason::Unreadable));
            }
            let path = file.locate(folder).map_err(problem)?;
            let src = open_file(&path, passwords.get(&i).map(String::as_str), first_color + i, file.layout.unwrap_or_default()).map_err(|e| {
                problem(match e.code.as_deref() {
                    Some("password") => Reason::Locked,
                    Some("office_missing") => Reason::NoOffice,
                    _ => Reason::Unreadable,
                })
            })?;
            // Boxes drawn before would cover something else.
            if file.pages.as_ref().is_some_and(|pages| *pages != office::fingerprint(&src.doc)) {
                return Err(problem(Reason::Relaid));
            }
            Ok(src)
        })
        .collect()
}

#[tauri::command]
pub fn path_exists(path: String) -> bool {
    Path::new(&path).exists()
}

/// Page ranges (1-based) of the split files, each holding up to `every` pages.
fn split_ranges(pages: usize, every: u32) -> Vec<std::ops::RangeInclusive<u32>> {
    let (n, every) = (pages as u32, every.max(1));
    (1..=n).step_by(every as usize).map(|a| a..=a.saturating_add(every - 1).min(n)).collect()
}

/// `<stem>-p03.pdf` for one page, `<stem>-p01-05.pdf` for several.
fn split_paths(base: &Path, pages: usize, every: u32) -> Vec<PathBuf> {
    let dir = base.parent().map(Path::to_path_buf).unwrap_or_default();
    let stem = base.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "page".into());
    let digits = pages.to_string().len().max(2);
    split_ranges(pages, every)
        .iter()
        .map(|r| {
            let (a, b) = (r.start(), r.end());
            dir.join(if a == b { format!("{stem}-p{a:0digits$}.pdf") } else { format!("{stem}-p{a:0digits$}-{b:0digits$}.pdf") })
        })
        .collect()
}

fn job_sources(state: &AppState, job: &ExportJob) -> ApiResult<HashMap<String, Arc<Source>>> {
    if job.pages.is_empty() {
        return Err(ApiError::with_code("There are no pages to export", "empty"));
    }
    job.pages.iter().map(|p| Ok((p.source_id.clone(), state.source(&p.source_id)?))).collect()
}

/// The fully assembled, processed document plus the file(s) it becomes.
#[tauri::command]
pub async fn export_pdf(app: AppHandle, state: State<'_, AppState>, job: ExportJob) -> ApiResult<ExportReport> {
    let sources = job_sources(&state, &job)?;
    state.export_abort.store(false, Ordering::Relaxed);
    let abort = state.export_abort.clone();
    blocking(move || {
        let emit = move |event: &str, payload: serde_json::Value| {
            let _ = app.emit(event, payload);
        };
        run_export(&emit, &job, &sources, &abort)
    })
    .await
    .inspect(|r| state.keep_output(r))
}

/// Event sink, so the pipeline runs (and is tested) without a Tauri app.
pub type Emit<'a> = &'a (dyn Fn(&str, serde_json::Value) + Sync);

/// Pixelated / blurred covers for a page's non-black redactions, with their placement.
fn obscured_covers(src: &Source, spec: &PageSpec, page: &assembler::AssembledPage) -> Result<Vec<(markup::ObscuredImage, [f32; 6])>, String> {
    let styled: Vec<_> = spec.redactions.iter().filter(|r| r.style != RedactStyle::Black).collect();
    if styled.is_empty() {
        return Ok(Vec::new());
    }
    let odd = page.total_rotation.rem_euclid(180) != 0;
    let (disp_w, disp_h) = if odd { (page.bbox.height(), page.bbox.width()) } else { (page.bbox.width(), page.bbox.height()) };
    // ~150 DPI is plenty: the cover keeps only blocks of 5 pt or more.
    let width_px = ((disp_w / 72.0 * 150.0) as u32).clamp(200, 3000);
    let rendered = renderer::render_page(&src.bytes, src.password.as_deref(), spec.page_index, width_px, spec.rotation)?.to_rgb8();
    let px_per_pt = rendered.width() as f32 / disp_w.max(1.0);
    Ok(styled
        .into_iter()
        .filter_map(|r| {
            let block_pt = markup::block_size_pt(r.rect.w * disp_w, r.rect.h * disp_h);
            let block_px = (block_pt * px_per_pt).round().max(2.0) as u32;
            let region = markup::crop_region(&rendered, &r.rect)?;
            let cover = markup::obscure(&region, r.style, block_px)?;
            Some((cover, markup::placement(&page.bbox, page.total_rotation, &r.rect)))
        })
        .collect())
}

fn run_export(emit: Emit, job: &ExportJob, sources: &HashMap<String, Arc<Source>>, abort: &AtomicBool) -> ApiResult<ExportReport> {
    let progress = |stage: &str, current: usize, total: usize| {
        emit("pdf://export-progress", serde_json::json!({ "stage": stage, "current": current, "total": total }));
    };
    let check = || if abort.load(Ordering::Relaxed) { Err(ApiError::cancelled()) } else { Ok(()) };

    // Output paths and collision handling: never touch a source file, never overwrite
    // silently.
    let base = PathBuf::from(&job.output_path);
    if base.as_os_str().is_empty() {
        return Err(ApiError::with_code("Choose an output path first", "no_output"));
    }
    let targets = if job.output_mode == OutputMode::Split { split_paths(&base, job.pages.len(), job.split_every) } else { vec![base.clone()] };
    let source_paths: HashSet<PathBuf> = sources.values().filter_map(|s| s.path.canonicalize().ok()).collect();
    for t in &targets {
        if t.canonicalize().map(|c| source_paths.contains(&c)).unwrap_or(false) {
            return Err(ApiError::with_code(format!("Refusing to overwrite the source file {}", t.display()), "source_overwrite"));
        }
        if t.exists() && !job.overwrite {
            return Err(ApiError::with_code(format!("{} already exists", t.display()), "exists"));
        }
    }

    let mut report = ExportReport { input_bytes: sources.values().map(|s| s.info.size).sum(), ..Default::default() };
    let Built { doc, pages, bookmarks, placed_images } = build(emit, job, sources, abort, &mut report)?;

    let mut outputs: Vec<(PathBuf, Document)> = if job.output_mode == OutputMode::Split {
        targets.iter().cloned().zip(split_ranges(job.pages.len(), job.split_every)).map(|(t, r)| (t, assembler::extract_pages(&doc, r))).collect()
    } else {
        vec![(base, doc)]
    };
    // Each file gets the bookmarks of the pages it holds.
    for (_, out) in &mut outputs {
        let held: HashSet<_> = out.get_pages().into_values().collect();
        outline::write(out, &bookmarks, |p| pages.get(p as usize).filter(|p| held.contains(&p.page_id)));
    }

    for (n, (path, mut out)) in outputs.into_iter().enumerate() {
        check()?;
        let bytes = match job.max_bytes {
            Some(limit) => fit_document(&out, job, limit, &placed_images, &mut report, &|step, of| progress("fit", step, of), abort)?,
            None => save_document(&mut out, job)?,
        };
        progress("write", n, targets.len());
        write_file(&path, &bytes, job.overwrite)?;
        report.output_bytes += bytes.len() as u64;
        report.outputs.push(OutputFile { path: path.display().to_string(), bytes: bytes.len() as u64 });
    }
    progress("done", 1, 1);
    Ok(report)
}

/// Saves a document in the best quality that stays within `limit` bytes. The finished file is
/// what is measured, so protection, form and bookmarks count too. Only pictures are touched,
/// and each try starts from the originals. If nothing fits, it is the smallest version.
fn fit_document(doc: &Document, job: &ExportJob, limit: u64, keep: &HashSet<lopdf::ObjectId>, report: &mut ExportReport, progress: &dyn Fn(usize, usize), abort: &AtomicBool) -> ApiResult<Vec<u8>> {
    let attempt = |opts: Option<&CompressOptions>| -> ApiResult<(Vec<u8>, Option<CompressStats>)> {
        let mut copy = doc.clone();
        let stats = opts.map(|o| compressor::compress_images_except(&mut copy, o, keep, abort));
        if abort.load(Ordering::Relaxed) {
            return Err(ApiError::cancelled());
        }
        Ok((save_document(&mut copy, job)?, stats))
    };
    let steps = compressor::steps_below(job.compression.as_ref());
    // The wanted quality, then a search among the coarser ones: about six more tries.
    let most = 2 + steps.len().checked_ilog2().unwrap_or(0) as usize;
    progress(0, most);
    let mut best = attempt(job.compression.as_ref())?;
    let mut used = None;
    let (mut low, mut high, mut tries) = (0, steps.len(), 1);
    while low < high && (used.is_some() || best.0.len() as u64 > limit) {
        let middle = (low + high) / 2;
        progress(tries.min(most - 1), most);
        tries += 1;
        let result = attempt(Some(&steps[middle]))?;
        if result.0.len() as u64 <= limit {
            (best, used, high) = (result, Some(middle), middle);
        } else {
            low = middle + 1;
            // Kept in case nothing fits.
            if used.is_none() && result.0.len() < best.0.len() {
                best = result;
            }
        }
    }
    let size = best.0.len() as u64;
    let mb = |b: u64| format!("{:.1} MB", (b as f64 / 100_000.0).ceil() / 10.0);
    if size > limit {
        report.warnings.push(format!("A file could not be made smaller than {}, so it is over your limit of {}. Splitting it or leaving out pages helps", mb(size), mb(limit)));
    } else if let Some(step) = used.map(|i| steps[i]) {
        report.warnings.push(format!("Pictures were reduced to {} DPI (quality {}) to stay under {}", step.max_dpi, step.jpeg_quality, mb(limit)));
    }
    if let Some(stats) = best.1 {
        let sum = report.compression.get_or_insert_with(Default::default);
        sum.images_seen += stats.images_seen;
        sum.images_rewritten += stats.images_rewritten;
        sum.images_downsampled += stats.images_downsampled;
        sum.bytes_before += stats.bytes_before;
        sum.bytes_after += stats.bytes_after;
    }
    Ok(best.0)
}

/// The finished pages in one document, before it is split and saved: assembled, redacted and
/// checked, with everything placed on top.
struct Built {
    doc: Document,
    /// Where each page came from.
    pages: Vec<assembler::AssembledPage>,
    bookmarks: Vec<Bookmark>,
    /// Signature pictures, which are small and stay as they are.
    placed_images: HashSet<lopdf::ObjectId>,
}

fn build(emit: Emit, job: &ExportJob, sources: &HashMap<String, Arc<Source>>, abort: &AtomicBool, report: &mut ExportReport) -> ApiResult<Built> {
    let progress = |stage: &str, current: usize, total: usize| {
        emit("pdf://export-progress", serde_json::json!({ "stage": stage, "current": current, "total": total }));
    };
    let check = || if abort.load(Ordering::Relaxed) { Err(ApiError::cancelled()) } else { Ok(()) };

    // Refused up front instead of leaving letters out silently.
    for (i, page) in job.pages.iter().enumerate() {
        for o in &page.overlays {
            if let OverlayItem::Text { text, .. } = &o.item {
                let bad = textfont::font().unsupported(text);
                if !bad.is_empty() {
                    return Err(ApiError::with_code(format!("The text placed on page {} has characters that cannot be printed: {bad}", i + 1), "unsupported_text"));
                }
            }
        }
    }

    if let Some(bad) = job.stamp.as_ref().filter(|s| s.image.is_none()).map(|s| textfont::font().unsupported(&s.text)).filter(|b| !b.is_empty()) {
        return Err(ApiError::with_code(format!("The stamp has characters that cannot be printed: {bad}"), "unsupported_text"));
    }

    // Fields are filled in the sources themselves, so that redaction, pixelated covers and OCR
    // all work on what the page will show.
    let mut filled = sources.clone();
    let mut changed: HashMap<&String, Vec<(u32, NormRect)>> = HashMap::new();
    for (id, src) in sources.iter().filter(|(_, s)| forms::has_form(&s.doc)) {
        let none = forms::Values::new();
        let values = job.fields.get(id).unwrap_or(&none);
        if let Some((field, bad)) = forms::unprintable(&src.doc, values).first() {
            return Err(ApiError::with_code(format!("The field “{field}” in {} has characters that cannot be printed: {bad}", src.info.name), "unsupported_text"));
        }
        let (copy, warnings) = fill_source(src, values)?;
        report.warnings.extend(warnings);
        changed.insert(id, forms::changed_places(&src.doc, values));
        filled.insert(id.clone(), Arc::new(copy));
    }
    let sources = &filled;
    if job.strip_annotations && !job.flatten_forms && changed.values().any(|c| !c.is_empty()) {
        report.warnings.push("Form fields were removed together with the values you filled in. Choose “Make fixed” for the form to keep them".into());
    }

    progress("assemble", 0, 1);
    let docs: HashMap<String, &Document> = sources.iter().map(|(k, v)| (k.clone(), v.doc.as_ref())).collect();
    let (mut doc, pages) = assembler::assemble(&docs, &job.pages).map_err(ApiError::new)?;
    if job.flatten_forms {
        forms::flatten(&mut doc).map_err(ApiError::new)?;
    }
    check()?;

    // Titles are held against what the boxes cover, which is gone once it is redacted.
    let redacting = job.pages.iter().any(|p| !p.redactions.is_empty());
    let keeps_metadata = !job.strip_metadata || job.metadata.is_some();
    let covered = (redacting && (keeps_metadata || !job.bookmarks.is_empty())).then(|| covered_texts(&doc, &pages, &job.pages));
    let bookmarks = safe_bookmarks(&pages, job, covered.as_ref(), &mut report.warnings)?;
    check()?;

    // Redaction first, so nothing downstream (OCR, compression) sees the removed content.
    let mut redacted_rects: Vec<Vec<Rect>> = vec![Vec::new(); pages.len()];
    let redact_total = job.pages.iter().filter(|p| !p.redactions.is_empty()).count();
    let mut done = 0;
    for (i, (spec, page)) in job.pages.iter().zip(&pages).enumerate() {
        if spec.redactions.is_empty() {
            continue;
        }
        progress("redact", done, redact_total);
        // Pixelate / blur covers are built from the original rendering before anything is
        // removed; they are painted over the black masks once the content is gone.
        let covers = match obscured_covers(&sources[&spec.source_id], spec, page) {
            Ok(c) => c,
            Err(e) => {
                report.warnings.push(format!("Page {}: pixelate/blur needs pdfium to render the page ({e}); black boxes used instead", i + 1));
                Vec::new()
            }
        };
        let rects: Vec<Rect> = spec.redactions.iter().map(|r| norm_rect_to_user(&page.bbox, page.total_rotation, &r.rect)).collect();
        let mut stats = redactor::redact_page(&mut doc, page.page_id, &rects).map_err(ApiError::new)?;
        stats.obscured = markup::paint_obscured(&mut doc, page.page_id, &covers).map_err(ApiError::new)?;
        report.redaction.add(&stats);
        redacted_rects[i] = rects;
        done += 1;
        check()?;
    }

    if redact_total > 0 {
        forms::prune(&mut doc, true);
    }

    for (spec, page) in job.pages.iter().zip(&pages) {
        report.highlights += markup::paint_highlights(&mut doc, page.page_id, &page.bbox, page.total_rotation, &spec.highlights).map_err(ApiError::new)?;
    }

    if job.strip_annotations {
        assembler::strip_annotations(&mut doc);
    }

    // OCR: pages with drawer results, plus image-only pages when Auto-OCR is on.
    let ocr_targets: Vec<usize> = job
        .pages
        .iter()
        .enumerate()
        .filter(|(_, p)| {
            p.ocr_words.is_some()
                || (job.auto_ocr && sources[&p.source_id].info.pages.get(p.page_index as usize).map(|pi| !pi.has_text).unwrap_or(false))
        })
        .map(|(i, _)| i)
        .collect();
    if !ocr_targets.is_empty() {
        let needs_engine = ocr_targets.iter().any(|&i| job.pages[i].ocr_words.is_none());
        let engine_ok = !needs_engine || {
            progress("ocr-models", 0, 1);
            let model_progress = |model: &str, done: u64, total: Option<u64>| {
                emit("pdf://ocr-model", serde_json::json!({ "model": model, "done": done, "total": total }));
            };
            match ocr::ensure_models(job.ocr_language, &model_progress) {
                Ok(()) => renderer::pdfium().is_ok() || {
                    report.warnings.push("Auto-OCR skipped: pdfium is not available to render pages".into());
                    false
                },
                Err(e) => {
                    report.warnings.push(format!("Auto-OCR skipped: {e}"));
                    false
                }
            }
        };
        let font = ocr::ocr_font(&mut doc);
        for (n, &i) in ocr_targets.iter().enumerate() {
            check()?;
            progress("ocr", n, ocr_targets.len());
            let spec = &job.pages[i];
            let words = match &spec.ocr_words {
                Some(w) => w.clone(),
                None if engine_ok => match ocr_source_page(&sources[&spec.source_id], spec.page_index, job.ocr_language) {
                    Ok(r) => r.words,
                    Err(e) => {
                        report.warnings.push(format!("OCR failed on page {}: {}", i + 1, e.message));
                        continue;
                    }
                },
                None => continue,
            };
            let page = &pages[i];
            // Words read before a field was filled in would bring its old value back.
            let mut exclude = redacted_rects[i].clone();
            if spec.ocr_words.is_some() {
                let places = changed.get(&spec.source_id).into_iter().flatten().filter(|(p, _)| *p == spec.page_index);
                exclude.extend(places.map(|(_, r)| norm_rect_to_user(&page.bbox, page.source_rotation, r)));
            }
            let added = ocr::inject_text_layer(&mut doc, page.page_id, font, &page.bbox, page.source_rotation, &words, &exclude)
                .map_err(ApiError::new)?;
            report.ocr_pages += (added > 0) as usize;
            report.ocr_words += added;
        }
    }
    check()?;

    // With a size to stay under, pictures are compressed at the very end.
    if let Some(opts) = job.compression.as_ref().filter(|_| job.max_bytes.is_none()) {
        progress("compress", 0, 1);
        report.compression = Some(compressor::compress_images(&mut doc, opts, abort));
        check()?;
    }

    if job.strip_metadata {
        metadata::strip(&mut doc);
    }
    if let Some(fields) = job.metadata.as_ref().filter(|f| !f.is_empty()) {
        metadata::apply(&mut doc, fields);
    }
    if let Some((texts, _)) = &covered {
        let telling: Vec<&str> = metadata::texts(&doc).into_iter().filter(|(_, text)| texts.found_in(text)).map(|(name, _)| name).collect();
        if !telling.is_empty() {
            report.warnings.push(format!("The document metadata still contains redacted text ({}). Turn on “Remove document details” or change it there", telling.join(", ")));
        }
    }

    // Always drop unreachable objects: this is what removes the original, unredacted
    // content streams and images from the file.
    doc.prune_objects();
    if job.clean_unused {
        doc.delete_zero_length_streams();
        doc.prune_objects();
    }

    // Read the result back before anything is written: no text may be left under a box.
    if redact_total > 0 {
        progress("verify", 0, 1);
        check_redactions(&mut doc, &redacted_rects, &mut report.warnings)?;
        check()?;
    }

    // Items the user placed go on top once the page itself is known to be clean. They leave
    // out whatever a box covers, which is read back as well.
    let mut placed_images = HashSet::new();
    if job.pages.iter().any(|p| !p.overlays.is_empty()) {
        let last = doc.max_id;
        let mut painter = overlay::Painter::new(&job.images).map_err(ApiError::new)?;
        for ((spec, page), boxes) in job.pages.iter().zip(&pages).zip(&redacted_rects) {
            report.placed += painter.paint(&mut doc, page.page_id, &page.bbox, page.total_rotation, &spec.overlays, boxes).map_err(ApiError::new)?;
        }
        placed_images = doc.objects.keys().filter(|id| id.0 > last).copied().collect();
        if renderer::pdfium().is_ok() && job.pages.iter().any(|p| !p.overlays.is_empty() && !p.redactions.is_empty()) {
            check_redactions(&mut doc, &redacted_rects, &mut report.warnings)?;
        }
        check()?;
    }

    // After the check, which would take a number or letter printed over a box for leftover text.
    if let Some(stamp) = &job.stamp {
        let ids: Vec<_> = pages.iter().map(|p| p.page_id).collect();
        let first = doc.max_id;
        stamp::paint(&mut doc, &ids, stamp, &redacted_rects).map_err(ApiError::new)?;
        placed_images.extend(doc.objects.keys().filter(|id| id.0 > first));
    }
    if let Some(opts) = &job.page_numbers {
        let ids: Vec<_> = pages.iter().map(|p| p.page_id).collect();
        numbering::paint(&mut doc, &ids, opts).map_err(ApiError::new)?;
    }

    Ok(Built { doc, pages, bookmarks, placed_images })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PictureFormat {
    Png,
    Jpeg,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PictureOptions {
    pub folder: String,
    /// Places in the job's pages to save; the whole job counts for page numbers.
    pub pages: Vec<usize>,
    /// File name in front of the page number.
    pub name: String,
    pub format: PictureFormat,
    pub dpi: u32,
    pub quality: u8,
    pub grayscale: bool,
}

/// Saves the pages of a job as pictures, one file each.
#[tauri::command]
pub async fn export_pictures(app: AppHandle, state: State<'_, AppState>, job: ExportJob, options: PictureOptions) -> ApiResult<ExportReport> {
    let sources = job_sources(&state, &job)?;
    state.export_abort.store(false, Ordering::Relaxed);
    let abort = state.export_abort.clone();
    blocking(move || {
        let emit = move |event: &str, payload: serde_json::Value| {
            let _ = app.emit(event, payload);
        };
        run_picture_export(&emit, job, &options, &sources, &abort)
    })
    .await
    .inspect(|r| {
        state.keep_output(r);
        *state.pictures.lock().unwrap() = r.outputs.iter().map(|o| PathBuf::from(&o.path)).collect();
    })
}

/// Pictures are taken of the finished document, never of the sources: what is redacted or
/// cropped away there cannot be seen on them.
fn run_picture_export(emit: Emit, mut job: ExportJob, options: &PictureOptions, sources: &HashMap<String, Arc<Source>>, abort: &AtomicBool) -> ApiResult<ExportReport> {
    let folder = Path::new(&options.folder);
    if !folder.is_dir() {
        return Err(ApiError::with_code("Choose a folder for the pictures", "no_output"));
    }
    let name = Path::new(&options.name).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "page".into());
    renderer::pdfium().map_err(|e| ApiError::with_code(e, "render"))?;

    // What does not show on a picture is left out.
    job.compression = None;
    job.max_bytes = None;
    job.bookmarks.clear();
    job.metadata = None;
    job.strip_metadata = true;
    job.password = None;
    job.auto_ocr = false;
    job.pages.iter_mut().for_each(|p| p.ocr_words = None);

    let mut report = ExportReport { input_bytes: sources.values().map(|s| s.info.size).sum(), ..Default::default() };
    let Built { mut doc, .. } = build(emit, &job, sources, abort, &mut report)?;
    let mut pdf = Vec::new();
    doc.save_to(&mut pdf)?;
    drop(doc);

    let extension = if options.format == PictureFormat::Png { "png" } else { "jpg" };
    let mut chosen: Vec<usize> = options.pages.iter().copied().filter(|&i| i < job.pages.len()).collect();
    chosen.sort_unstable();
    chosen.dedup();
    let total = chosen.len();
    let paths = free_picture_paths(folder, &name, extension, &chosen, job.pages.len());
    renderer::render_pages(&pdf, options.dpi.clamp(36, 1200), &chosen, |i, img| {
        if abort.load(Ordering::Relaxed) {
            return Err(ApiError::cancelled());
        }
        emit("pdf://export-progress", serde_json::json!({ "stage": "pictures", "current": i, "total": total }));
        let img = if options.grayscale { image::DynamicImage::ImageLuma8(img.to_luma8()) } else { image::DynamicImage::ImageRgb8(img.to_rgb8()) };
        let bytes = match options.format {
            PictureFormat::Png => picture::write_png(&img, options.dpi),
            PictureFormat::Jpeg => picture::write_jpeg(&img, options.quality, options.dpi),
        }
        .map_err(ApiError::new)?;
        let path = &paths[i];
        let tmp = path.with_extension(format!("{extension}.anvil-tmp"));
        std::fs::write(&tmp, &bytes)?;
        if path.exists() {
            let _ = std::fs::remove_file(&tmp);
            return Err(ApiError::with_code(format!("{} already exists", path.display()), "exists"));
        }
        std::fs::rename(&tmp, path)?;
        report.output_bytes += bytes.len() as u64;
        report.outputs.push(OutputFile { path: path.display().to_string(), bytes: bytes.len() as u64 });
        Ok(())
    })?;
    emit("pdf://export-progress", serde_json::json!({ "stage": "done", "current": 1, "total": 1 }));
    Ok(report)
}

/// `<name>-p01.png` … for the chosen pages, or `<name>-2-p01.png` … if any of these is taken.
fn free_picture_paths(folder: &Path, name: &str, extension: &str, chosen: &[usize], total: usize) -> Vec<PathBuf> {
    let digits = total.to_string().len().max(2);
    let set = |n: usize| -> Vec<PathBuf> {
        let suffix = if n == 1 { String::new() } else { format!("-{n}") };
        chosen.iter().map(|i| folder.join(format!("{name}{suffix}-p{:0digits$}.{extension}", i + 1))).collect()
    };
    (1..).map(set).find(|paths| paths.iter().all(|p| !p.exists())).unwrap_or_default()
}

/// The same steps for several files, each saved as a file of its own.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManyOptions {
    pub folder: String,
    /// Put after the name of each file.
    pub suffix: String,
    pub compression: Option<CompressOptions>,
    pub max_bytes: Option<u64>,
    pub strip_metadata: bool,
    pub page_numbers: Option<PageNumbers>,
    pub stamp: Option<Stamp>,
}

/// What became of one of several files.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ManyResult {
    input_bytes: u64,
    output: Option<OutputFile>,
    warnings: Vec<String>,
    /// With the code `cancelled` for files that were not reached.
    error: Option<ApiError>,
}

/// Runs the same steps on each file. One that cannot be done is reported and the rest goes on.
#[tauri::command]
pub async fn export_many(app: AppHandle, state: State<'_, AppState>, paths: Vec<String>, options: ManyOptions) -> ApiResult<Vec<ManyResult>> {
    state.export_abort.store(false, Ordering::Relaxed);
    let abort = state.export_abort.clone();
    let results = blocking(move || {
        let emit = move |event: &str, payload: serde_json::Value| {
            let _ = app.emit(event, payload);
        };
        run_many(&emit, &paths, &options, &abort)
    })
    .await?;
    if let Some(first) = results.iter().find_map(|r| r.output.as_ref()) {
        *state.last_output.lock().unwrap() = Some(PathBuf::from(&first.path));
    }
    Ok(results)
}

fn run_many(emit: Emit, paths: &[String], options: &ManyOptions, abort: &AtomicBool) -> ApiResult<Vec<ManyResult>> {
    let folder = Path::new(&options.folder);
    if !folder.is_dir() {
        return Err(ApiError::with_code("Choose a folder for the files", "no_output"));
    }
    let mut results = Vec::with_capacity(paths.len());
    for (i, path) in paths.iter().enumerate() {
        if abort.load(Ordering::Relaxed) {
            results.push(ManyResult { error: Some(ApiError::cancelled()), ..Default::default() });
            continue;
        }
        emit("pdf://many-progress", serde_json::json!({ "file": i, "result": null }));
        // A file that trips up a library must not end the others.
        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| one_of_many(emit, Path::new(path), folder, options, abort)));
        let result = match done {
            Ok(Ok(r)) => r,
            Ok(Err(e)) => ManyResult { error: Some(e), ..Default::default() },
            Err(_) => ManyResult { error: Some(ApiError::new("This file could not be processed")), ..Default::default() },
        };
        emit("pdf://many-progress", serde_json::json!({ "file": i, "result": result }));
        results.push(result);
    }
    Ok(results)
}

/// One file through the ordinary export, with all its pages and bookmarks as they are.
fn one_of_many(emit: Emit, path: &Path, folder: &Path, options: &ManyOptions, abort: &AtomicBool) -> ApiResult<ManyResult> {
    let src = Arc::new(open_one(path, None, 0)?);
    let id = src.info.id.clone();
    let job = ExportJob {
        pages: (0..src.info.pages.len() as u32).map(|page_index| PageSpec { source_id: id.clone(), page_index, ..Default::default() }).collect(),
        output_mode: OutputMode::Merge,
        split_every: 1,
        output_path: free_path(folder, path, &options.suffix).display().to_string(),
        overwrite: false,
        compression: options.compression,
        max_bytes: options.max_bytes,
        strip_metadata: options.strip_metadata,
        metadata: None,
        auto_ocr: false,
        ocr_language: OcrLanguage::default(),
        strip_annotations: false,
        clean_unused: true,
        password: None,
        page_numbers: options.page_numbers.clone(),
        stamp: options.stamp.clone(),
        images: HashMap::new(),
        fields: HashMap::new(),
        flatten_forms: false,
        bookmarks: src.info.bookmarks.clone(),
        unchecked_bookmarks: None,
    };
    if job.pages.is_empty() {
        return Err(ApiError::with_code("There are no pages to export", "empty"));
    }
    let report = run_export(emit, &job, &HashMap::from([(id, src)]), abort)?;
    Ok(ManyResult { input_bytes: report.input_bytes, output: report.outputs.into_iter().next(), warnings: report.warnings, error: None })
}

/// `<name><suffix>.pdf` in the folder, or `<name><suffix>-2.pdf` … when taken.
fn free_path(folder: &Path, source: &Path, suffix: &str) -> PathBuf {
    let stem = source.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "document".into());
    let suffix: String = suffix.chars().filter(|c| !c.is_control() && !r#"/\:*?"<>|"#.contains(*c)).collect();
    let name = format!("{stem}{}", suffix.trim_end_matches([' ', '.']));
    (1..)
        .map(|n| folder.join(if n == 1 { format!("{name}.pdf") } else { format!("{name}-{n}.pdf") }))
        .find(|p| !p.exists())
        .unwrap_or_else(|| folder.join(format!("{name}.pdf")))
}

/// The texts under all boxes, and why they may be incomplete. `doc` is the output before
/// redaction.
fn covered_texts(doc: &Document, pages: &[assembler::AssembledPage], specs: &[PageSpec]) -> (covered::Covered, Option<String>) {
    let covered_pages: Vec<CoveredPage> = specs
        .iter()
        .zip(pages)
        .map(|(spec, page)| CoveredPage { page, boxes: spec.redactions.iter().map(|r| norm_rect_to_user(&page.bbox, page.total_rotation, &r.rect)).collect() })
        .collect();
    let read = || -> Result<_, String> {
        let mut shown = doc.clone();
        // Boxes may lie in margins that are cropped away.
        for p in pages {
            shown.get_dictionary_mut(p.page_id).map_err(|e| e.to_string())?.set("CropBox", content::rect_to_obj(&p.bbox));
        }
        forms::flatten(&mut shown)?;
        let mut bytes = Vec::new();
        shown.save_to(&mut bytes).map_err(|e| e.to_string())?;
        covered::read(&bytes, doc, &covered_pages)
    };
    let (mut texts, unread) = match read() {
        Ok((texts, unread)) => (texts, (!unread.is_empty()).then(|| format!("The redaction on {} covers something that is not readable text, such as a scan", page_list(&unread)))),
        Err(e) => (covered::Covered::default(), Some(format!("The text under the redactions could not be read ({e})"))),
    };
    for (spec, p) in specs.iter().zip(&covered_pages).filter(|(_, p)| !p.boxes.is_empty()) {
        covered::add_placed(&mut texts, p, p.page.source_rotation, spec.ocr_words.iter().flatten().map(|w| (w.text.as_str(), w.rect)));
        for o in &spec.overlays {
            if let OverlayItem::Text { text, .. } = &o.item {
                covered::add_placed(&mut texts, p, p.page.total_rotation, std::iter::once((text.as_str(), o.rect)));
            }
        }
    }
    (texts, unread)
}

/// The bookmarks to export. With redactions, titles that repeat what a box covers are replaced,
/// and bookmarks to a page with boxes lead to its top.
fn safe_bookmarks(pages: &[assembler::AssembledPage], job: &ExportJob, covered: Option<&(covered::Covered, Option<String>)>, warnings: &mut Vec<String>) -> ApiResult<Vec<Bookmark>> {
    let mut list = outline::select(&job.bookmarks, |p| (p as usize) < pages.len());
    for b in &mut list {
        let spec = b.page.map(|p| &job.pages[p as usize]);
        // Heights were noted before the page was turned.
        if spec.is_some_and(|s| !s.redactions.is_empty() || s.rotation % 360 != 0) {
            b.y = None;
        }
    }
    let Some((texts, unread)) = covered.filter(|_| !list.is_empty()) else { return Ok(list) };
    if let Some(why) = unread {
        match job.unchecked_bookmarks {
            None => return Err(ApiError::with_code(format!("{why}. The bookmark titles cannot be checked against it"), "bookmark_check")),
            Some(UncheckedBookmarks::Drop) => {
                warnings.push("The bookmarks were left out, because their titles could not be checked against the redactions".into());
                return Ok(vec![]);
            }
            Some(UncheckedBookmarks::Keep) => {}
        }
    }
    let mut replaced = 0;
    for b in list.iter_mut().filter(|b| texts.found_in(&b.title)) {
        b.title = outline::REDACTED.into();
        replaced += 1;
    }
    if replaced > 0 {
        let (what, verb) = if replaced == 1 { ("bookmark title repeats", "was") } else { ("bookmark titles repeat", "were") };
        warnings.push(format!("{replaced} {what} redacted text and {verb} exported as “{}”", outline::REDACTED));
    }
    Ok(list)
}

fn page_list(indexes: &[usize]) -> String {
    let pages = indexes.iter().map(|i| (i + 1).to_string()).collect::<Vec<_>>().join(", ");
    format!("output page {pages}")
}

fn check_redactions(doc: &mut Document, rects: &[Vec<Rect>], warnings: &mut Vec<String>) -> ApiResult<()> {
    if renderer::pdfium().is_err() {
        warnings.push("Redaction check skipped: pdfium is not available to read the result back".into());
        return Ok(());
    }
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes)?;
    let left = search::leftover_text(&bytes, rects).map_err(|e| ApiError::with_code(format!("Redaction check failed: {e}"), "redaction_check"))?;
    if left.is_empty() {
        return Ok(());
    }
    let pages = left.iter().map(|i| (i + 1).to_string()).collect::<Vec<_>>().join(", ");
    Err(ApiError::with_code(
        format!("Some text under a redaction box could not be removed (output page {pages}). Nothing was written. Enlarge the box and export again."),
        "redaction_check",
    ))
}

fn save_document(doc: &mut Document, job: &ExportJob) -> ApiResult<Vec<u8>> {
    if job.clean_unused {
        doc.renumber_objects();
    }
    doc.compress();
    if let Some(pw) = job.password.as_ref().filter(|p| !p.user.is_empty() || !p.owner.is_empty()) {
        let mut perms = Permissions::all();
        if !pw.allow_print {
            perms.remove(Permissions::PRINTABLE | Permissions::PRINTABLE_IN_HIGH_QUALITY);
        }
        if !pw.allow_copy {
            perms.remove(Permissions::COPYABLE);
        }
        let mut key = [0u8; 32];
        key[..16].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
        key[16..].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
        let aes: Arc<dyn lopdf::encryption::crypt_filters::CryptFilter> = Arc::new(lopdf::encryption::crypt_filters::Aes256CryptFilter);
        let owner = if pw.owner.is_empty() { pw.user.clone() } else { pw.owner.clone() };
        let version = EncryptionVersion::V5 {
            encrypt_metadata: true,
            crypt_filters: std::collections::BTreeMap::from([(b"StdCF".to_vec(), aes)]),
            file_encryption_key: &key,
            stream_filter: b"StdCF".to_vec(),
            string_filter: b"StdCF".to_vec(),
            owner_password: &owner,
            user_password: &pw.user,
            permissions: perms,
        };
        let state = EncryptionState::try_from(version).map_err(|e| ApiError::new(format!("encryption setup failed: {e}")))?;
        doc.encrypt(&state)?;
    }
    let linearize = job.clean_unused && job.password.is_none();
    let opts = SaveOptions::builder().use_object_streams(true).use_xref_streams(true).linearize(linearize).build();
    let mut buf = Vec::new();
    doc.save_with_options(&mut buf, opts)?;
    Ok(buf)
}

pub const APP_ID: &str = "pdf-anvil";
/// Image Smithy, which goes on with pages saved as pictures.
const SEND_TO: &str = "img-forge";

/// Longest list of file names one program can be started with; Windows allows 32,767 characters.
const MAX_NAMES: usize = if cfg!(windows) { 30_000 } else { 200_000 };

fn too_many(files: &[PathBuf]) -> bool {
    files.iter().map(|f| f.as_os_str().len() + 3).sum::<usize>() > MAX_NAMES
}

#[derive(Debug, Serialize)]
pub struct Target {
    id: String,
    name: String,
}

fn targets_in(dir: &Path, files: &[PathBuf]) -> Vec<Target> {
    let found = suite::targets(dir, APP_ID, files).into_iter();
    found.filter(|e| e.id == SEND_TO).map(|e| Target { id: e.id, name: e.name }).collect()
}

/// The installed apps that the pictures saved last can be sent to.
#[tauri::command]
pub fn picture_targets(state: State<'_, AppState>) -> Vec<Target> {
    suite_dir().map(|d| targets_in(&d, &state.pictures.lock().unwrap())).unwrap_or_default()
}

#[tauri::command]
pub fn send_pictures(state: State<'_, AppState>, target: String) -> ApiResult<()> {
    let files = state.pictures.lock().unwrap().clone();
    let dir = suite_dir().filter(|d| targets_in(d, &files).iter().any(|t| t.id == target));
    let dir = dir.ok_or_else(|| ApiError::new("That app was not found. Open it once, then try again."))?;
    if too_many(&files) {
        return Err(ApiError::new("These are too many pictures to send at once"));
    }
    suite::send(&dir, APP_ID, &target, &files).map_err(|e| ApiError::new(e.to_string()))
}

/// Where the apps leave notes for each other.
pub fn suite_dir() -> Option<std::path::PathBuf> {
    dirs::config_dir().map(|d| d.join(crate::suite::DIR))
}

/// The newest release, if it is newer than this app.
#[tauri::command]
pub async fn newer_version(app: tauri::AppHandle) -> Option<String> {
    let current = app.package_info().version.to_string();
    tauri::async_runtime::spawn_blocking(move || crate::update::check("pdf-smithy", &current)).await.ok().flatten()
}

#[tauri::command]
pub fn open_download_page() {
    crate::update::open_page("pdf-smithy", suite_dir());
}

#[tauri::command]
pub fn open_office_page() {
    office::open_download_page();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::testutil::text_pdf;
    use lopdf::content::Content;

    #[test]
    fn page_pictures_go_to_image_smithy() {
        let tmp = tempfile::tempdir().unwrap();
        for id in [APP_ID, SEND_TO, "cut-forge"] {
            suite::register(tmp.path(), id, id, "1.0.0", &["jpg", "png"]).unwrap();
        }
        let ids = |files: &[PathBuf]| targets_in(tmp.path(), files).into_iter().map(|t| t.id).collect::<Vec<_>>();
        assert_eq!(ids(&["/p/a-p01.png".into(), "/p/a-p02.png".into()]), [SEND_TO]);
        assert!(ids(&["/p/a.pdf".into()]).is_empty());
        assert!(ids(&[]).is_empty(), "nothing saved yet");
        assert!(!too_many(&["/p/a.png".into()]));
        assert!(too_many(&vec![PathBuf::from("/p/a.png"); 20_000]));
    }

    fn job_with(password: Option<PasswordOptions>, clean: bool) -> ExportJob {
        ExportJob {
            pages: vec![],
            output_mode: OutputMode::Merge,
            split_every: 1,
            output_path: String::new(),
            overwrite: false,
            compression: None,
            max_bytes: None,
            strip_metadata: false,
            metadata: None,
            auto_ocr: false,
            ocr_language: OcrLanguage::default(),
            strip_annotations: false,
            clean_unused: clean,
            password,
            page_numbers: None,
            stamp: None,
            images: HashMap::new(),
            fields: HashMap::new(),
            flatten_forms: false,
            bookmarks: vec![],
            unchecked_bookmarks: None,
        }
    }

    #[test]
    fn saves_with_object_streams_and_linearization() {
        let mut doc = text_pdf(&["one", "two"]);
        let bytes = save_document(&mut doc, &job_with(None, true)).unwrap();
        let back = Document::load_mem(&bytes).unwrap();
        assert_eq!(crate::pdf::testutil::page_texts(&back), vec!["one", "two"]);
    }

    #[test]
    fn aes256_password_round_trip() {
        let mut doc = text_pdf(&["classified"]);
        let pw = PasswordOptions { user: "open-me".into(), owner: "owner".into(), allow_print: true, allow_copy: false };
        let bytes = save_document(&mut doc, &job_with(Some(pw), false)).unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains("classified"));
        let back = Document::load_mem_with_options(&bytes, lopdf::LoadOptions::with_password("open-me")).unwrap();
        assert_eq!(crate::pdf::testutil::page_texts(&back), vec!["classified"]);
    }

    /// Full pipeline on files: merge + redact + compress + scrub metadata, then split.
    #[test]
    fn export_pipeline_end_to_end() {
        use crate::pdf::geom::NormRect;
        use crate::pdf::testutil::{image_pdf, page_texts, text_pdf_at, with_metadata};
        let dir = std::env::temp_dir().join(format!("pdf-anvil-e2e-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut secret = text_pdf_at("IBAN AT611904300234573201", 72.0, 700.0, 20.0);
        with_metadata(&mut secret);
        let mut photo = image_pdf(1200, 1200, 144.0);
        let (a, b) = (dir.join("secret.pdf"), dir.join("photo.pdf"));
        secret.save(&a).unwrap();
        photo.save(&b).unwrap();

        let sa = open_one(&a, None, 0).unwrap();
        let sb = open_one(&b, None, 1).unwrap();
        let (ida, idb) = (sa.info.id.clone(), sb.info.id.clone());
        let sources: HashMap<String, Arc<Source>> = [(ida.clone(), Arc::new(sa)), (idb.clone(), Arc::new(sb))].into_iter().collect();

        // Redact everything after "IBAN " (x from 132pt) on the 612x792 page, in display coords.
        let redaction = NormRect { x: 125.0 / 612.0, y: 1.0 - 725.0 / 792.0, w: 0.75, h: 40.0 / 792.0 };
        let spec = |sid: &str, r: Vec<NormRect>| PageSpec {
            source_id: sid.into(),
            page_index: 0,
            redactions: r.into_iter().map(|rect| crate::pdf::markup::Redaction { rect, style: Default::default() }).collect(),
            ..Default::default()
        };
        let mut job = job_with(None, true);
        job.pages = vec![spec(&idb, vec![]), spec(&ida, vec![redaction])];
        job.output_path = dir.join("out.pdf").display().to_string();
        job.compression = Some(CompressOptions { max_dpi: 150.0, jpeg_quality: 75, grayscale: false });
        job.strip_metadata = true;

        let events = std::sync::Mutex::new(Vec::new());
        let emit = |e: &str, _: serde_json::Value| events.lock().unwrap().push(e.to_string());
        let report = run_export(&emit, &job, &sources, &AtomicBool::new(false)).unwrap();
        assert_eq!(report.outputs.len(), 1);
        assert!(report.redaction.glyphs_removed >= 19, "{:?}", report.redaction);
        assert!(report.output_bytes < report.input_bytes / 3, "{} -> {}", report.input_bytes, report.output_bytes);
        assert!(events.lock().unwrap().iter().any(|e| e == "pdf://export-progress"));

        let bytes = std::fs::read(dir.join("out.pdf")).unwrap();
        let out = Document::load_mem(&bytes).unwrap();
        let texts = page_texts(&out);
        assert_eq!(texts[0], "Caption", "page order kept");
        assert!(texts[1].starts_with("IBAN") && !texts[1].contains("AT61"), "{texts:?}");
        let raw = String::from_utf8_lossy(&bytes);
        assert!(!raw.contains("Jane Secret") && !raw.contains("AT61"));
        assert_eq!(crate::pdf::metadata::inspect(&out).found_count, 0);

        // Same pages, split; existing files are refused without overwrite.
        job.output_mode = OutputMode::Split;
        let report = run_export(&emit, &job, &sources, &AtomicBool::new(false)).unwrap();
        assert_eq!(report.outputs.len(), 2);
        assert!(dir.join("out-p02.pdf").exists());
        let err = run_export(&emit, &job, &sources, &AtomicBool::new(false)).unwrap_err();
        assert_eq!(err.code.as_deref(), Some("exists"));

        // Never writes over an input file, even with overwrite.
        job.output_mode = OutputMode::Merge;
        job.output_path = a.display().to_string();
        job.overwrite = true;
        let err = run_export(&emit, &job, &sources, &AtomicBool::new(false)).unwrap_err();
        assert_eq!(err.code.as_deref(), Some("source_overwrite"));
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A photo is a page like any other: it can stand between PDF pages, be turned and redacted.
    #[test]
    fn photos_are_exported_between_pdf_pages() {
        use crate::pdf::geom::NormRect;
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("text.pdf"), dir.path().join("Photo.JPG"));
        text_pdf(&["one", "two"]).save(&a).unwrap();
        std::fs::write(&b, picture::tests::photo(320, 240, 6)).unwrap();
        let (sa, sb) = (open_file(&a, None, 0, Default::default()).unwrap(), open_file(&b, None, 1, Default::default()).unwrap());
        assert!(!sa.info.picture && sb.info.picture);
        assert_eq!((sb.info.pages.len(), sb.info.pages[0].paper.as_str(), sb.info.pages[0].has_text), (1, "A4", false));
        assert!(sb.info.pages[0].width_pt < sb.info.pages[0].height_pt, "upright by its orientation");
        let letter = relayout(&sb, PictureLayout { page: picture::PageSize::Letter, margin_mm: 0.0 }).unwrap();
        assert_eq!((letter.info.id.as_str(), letter.info.pages[0].paper.as_str()), (sb.info.id.as_str(), "Letter"));

        let (ida, idb) = (sa.info.id.clone(), sb.info.id.clone());
        let sources: HashMap<String, Arc<Source>> = [(ida.clone(), Arc::new(sa)), (idb.clone(), Arc::new(sb))].into_iter().collect();
        let page = |id: &str, page_index| PageSpec { source_id: id.into(), page_index, ..Default::default() };
        let mut job = job_with(None, true);
        let all = NormRect { x: 0.0, y: 0.0, w: 1.0, h: 1.0 };
        let covered = markup::Redaction { rect: all, style: Default::default() };
        job.pages = vec![page(&ida, 0), PageSpec { rotation: 90, redactions: vec![covered], ..page(&idb, 0) }, page(&ida, 1)];
        job.output_path = dir.path().join("out.pdf").display().to_string();
        let report = run_export(&|_, _| {}, &job, &sources, &AtomicBool::new(false)).unwrap();
        assert_eq!(report.redaction.images_burned, 1);
        let bytes = std::fs::read(dir.path().join("out.pdf")).unwrap();
        assert_eq!(crate::pdf::testutil::page_texts(&Document::load_mem(&bytes).unwrap()), ["one", "", "two"]);
        std::fs::write(&b, b"not a picture").unwrap();
        assert!(open_file(&b, None, 0, Default::default()).is_err());
    }

    /// The file as written stays under the limit, in the best quality that does, with redaction,
    /// placed text and encryption included.
    #[test]
    fn fits_under_a_size() {
        use crate::pdf::geom::NormRect;
        use crate::pdf::testutil::page_texts;
        crate::pdf::renderer::init(None);
        let dir = tempfile::tempdir().unwrap();
        // Photographic noise that does not compress for free.
        let mut seed = 1u32;
        let noisy = image::RgbImage::from_fn(640, 640, |x, y| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let n = (seed >> 27) as u8;
            image::Rgb([(x / 7) as u8 ^ n, (y / 7) as u8 ^ n, 100 + n])
        });
        let photo = dir.path().join("photo.jpg");
        image::DynamicImage::ImageRgb8(noisy).save(&photo).unwrap();
        let text = dir.path().join("text.pdf");
        text_pdf(&["IBAN AT611904300234573201"]).save(&text).unwrap();
        let (sa, sb) = (open_file(&photo, None, 0, Default::default()).unwrap(), open_one(&text, None, 1).unwrap());
        let (ida, idb) = (sa.info.id.clone(), sb.info.id.clone());
        let sources: HashMap<String, Arc<Source>> = [(ida.clone(), Arc::new(sa)), (idb.clone(), Arc::new(sb))].into_iter().collect();
        let mut job = job_with(Some(PasswordOptions { user: "open".into(), owner: String::new(), allow_print: true, allow_copy: true }), true);
        let secret = markup::Redaction { rect: NormRect { x: 125.0 / 612.0, y: 1.0 - 725.0 / 792.0, w: 0.75, h: 40.0 / 792.0 }, style: Default::default() };
        job.pages = vec![PageSpec { source_id: ida, ..Default::default() }, PageSpec { source_id: idb, redactions: vec![secret], ..Default::default() }];
        job.overwrite = true;
        let out = dir.path().join("out.pdf");
        job.output_path = out.display().to_string();
        let run = |job: &ExportJob| {
            let report = run_export(&|_, _| {}, job, &sources, &AtomicBool::new(false)).unwrap();
            let size = std::fs::metadata(&out).unwrap().len();
            assert_eq!(size, report.output_bytes);
            (size, report)
        };
        let (full, _) = run(&job);

        // Roomy limits change nothing.
        job.max_bytes = Some(full + 10_000);
        let (size, report) = run(&job);
        assert!(size.abs_diff(full) < 200 && !report.warnings.iter().any(|w| w.contains("reduced")), "{size} {full} {:?}", report.warnings);

        let mut last = 0;
        for limit in [full / 12, full / 5, full / 2] {
            job.max_bytes = Some(limit);
            let (size, report) = run(&job);
            assert!(size <= limit, "{size} > {limit}");
            assert!(size > last, "more room gives a better picture: {full} {limit} {last} {size} {:?}", report.warnings);
            assert!(report.warnings.iter().any(|w| w.starts_with("Pictures were reduced to")), "{:?}", report.warnings);
            last = size;
        }
        let back = Document::load_mem_with_options(&std::fs::read(&out).unwrap(), lopdf::LoadOptions::with_password("open")).unwrap();
        assert!(page_texts(&back)[1].starts_with("IBAN") && !page_texts(&back)[1].contains("AT61"));

        job.compression = Some(CompressOptions { max_dpi: 150.0, jpeg_quality: 80, grayscale: false });
        job.max_bytes = None;
        let (wanted, _) = run(&job);
        job.max_bytes = Some(wanted + 2_000);
        assert!(run(&job).0.abs_diff(wanted) < 200, "the wanted quality is used when it fits");

        // Out of reach: the smallest version, and an honest word about it.
        job.max_bytes = Some(1_000);
        let (size, report) = run(&job);
        assert!(size > 1_000 && size < full / 12);
        assert!(report.warnings.iter().any(|w| w.contains("could not be made smaller than")), "{:?}", report.warnings);

        // Each file of a split counts for itself.
        job.max_bytes = Some(full / 6);
        job.output_mode = OutputMode::Split;
        let report = run_export(&|_, _| {}, &job, &sources, &AtomicBool::new(false)).unwrap();
        assert!(report.outputs.len() == 2 && report.outputs.iter().all(|o| o.bytes <= full / 6));
    }

    /// The whole way through a project file: no redacted text in it, changed and locked files
    /// are held back, and what comes back is what was there. Needs pdfium.
    #[test]
    fn projects_keep_the_work_but_not_what_is_redacted() {
        use serde_json::json;
        if !crate::pdf::renderer::init(None) {
            eprintln!("pdfium not available; skipping");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let (a, b, c) = (dir.path().join("form.pdf"), dir.path().join("photo.jpg"), dir.path().join("locked.pdf"));
        // The field `person.name` is on both pages at y 700 to 720, x 100 (first) and 400 (second).
        crate::pdf::testutil::form_pdf().save(&a).unwrap();
        std::fs::write(&b, picture::tests::photo(64, 48, 1)).unwrap();
        let pw = PasswordOptions { user: "sesame".into(), owner: String::new(), allow_print: true, allow_copy: true };
        std::fs::write(&c, save_document(&mut text_pdf(&["Miller"]), &job_with(Some(pw), false)).unwrap()).unwrap();
        let layout = PictureLayout { page: picture::PageSize::Letter, margin_mm: 5.0 };
        let open: Vec<Arc<Source>> = [(&a, None), (&b, None), (&c, Some("sesame"))].map(|(p, pw)| Arc::new(open_file(p, pw, 0, layout).unwrap())).into();
        let ids: Vec<&str> = open.iter().map(|s| s.info.id.as_str()).collect();
        let sources: HashMap<String, Arc<Source>> = open.iter().map(|s| (s.info.id.clone(), s.clone())).collect();

        // A turned page, so the box and the field are in different frames.
        let mut boxed = project::tests::page(0, 1, json!([{ "x": 0.85, "y": 0.7, "w": 0.1, "h": 0.05, "style": "black" }]), json!([]));
        boxed["rotation"] = json!(90);
        let over_text = json!([{ "x": 0.1, "y": 0.06, "w": 0.6, "h": 0.06, "style": "pixelate" }]);
        let pages = json!([boxed, project::tests::page(1, 0, json!([]), json!([])), project::tests::page(2, 0, over_text, json!([]))]);
        let mark = |title: &str| json!({ "level": 0, "title": title, "from": null, "heading": null, "page": 2, "y": null, "open": true });
        let mut job = project::tests::job(&ids, pages, json!([mark("Letter to Miller"), mark("Annex")]), json!({ "dpi": 110 }));
        job.files[0].fields = HashMap::from([("person.name".to_string(), vec!["Topsecret".to_string()]), ("choice".to_string(), vec!["b".to_string()])]);
        let path = dir.path().join("work.pdfanvil");
        let project = describe(job.clone(), &sources).unwrap();
        project::write(&path, &project).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        for secret in ["Topsecret", "Miller", "sesame"] {
            assert!(!text.contains(secret), "{secret} in {text}");
        }
        assert!(text.contains("Annex") && text.contains("\"choice\":[\"b\"]"), "{text}");

        let back = project::read(&path).unwrap();
        let reasons = |passwords: &[(usize, &str)]| -> Vec<Option<Reason>> {
            let passwords = passwords.iter().map(|(i, p)| (*i, p.to_string())).collect();
            open_project_files(&back, path.parent(), &passwords, 0).into_iter().map(|r| r.err().map(|p| p.reason)).collect()
        };
        assert_eq!(reasons(&[]), [None, None, Some(Reason::Locked)]);
        assert_eq!(reasons(&[(2, "wrong")]), [None, None, Some(Reason::Locked)]);
        let opened = open_project_files(&back, path.parent(), &HashMap::from([(2, "sesame".to_string())]), 0);
        assert_eq!(opened[1].as_ref().unwrap().info.pages[0].paper, "Letter", "the photo's page size comes back");
        assert!(opened[2].is_ok());
        std::fs::write(&b, picture::tests::photo(64, 48, 3)).unwrap();
        std::fs::remove_file(&a).unwrap();
        assert_eq!(reasons(&[(2, "sesame")]), [Some(Reason::Missing), Some(Reason::Changed), None]);

        // Without the box the value is kept.
        let mut free = serde_json::to_value(project::tests::page(0, 1, json!([]), json!([]))).unwrap();
        free["rotation"] = json!(90);
        let mut job = project::tests::job(&ids[..1], json!([free]), json!([]), json!({}));
        job.files[0].fields = HashMap::from([("person.name".to_string(), vec!["Topsecret".to_string()])]);
        assert!(serde_json::to_string(&describe(job, &sources).unwrap()).unwrap().contains("Topsecret"));
    }

    /// Pictures show boxes, pixelation, placed items and crops, and never what lies below. Needs
    /// pdfium.
    #[test]
    fn pictures_of_pages_show_the_finished_result() {
        use crate::pdf::geom::{Margins, NormRect};
        use crate::pdf::overlay::Overlay;
        if !crate::pdf::renderer::init(None) {
            eprintln!("pdfium not available; skipping");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("secret.pdf");
        text_pdf(&["SECRET", "SECRET", "SECRET"]).save(&a).unwrap();
        let src = open_one(&a, None, 0).unwrap();
        let id = src.info.id.clone();
        let sources: HashMap<String, Arc<Source>> = [(id.clone(), Arc::new(src))].into_iter().collect();
        // The text sits at (72, 700) in 24 pt on a Letter page.
        let text = NormRect { x: 60.0 / 612.0, y: 60.0 / 792.0, w: 160.0 / 612.0, h: 50.0 / 792.0 };
        let page = |index: u32| PageSpec { source_id: id.clone(), page_index: index, ..Default::default() };
        let mark = Overlay { rect: NormRect { x: 0.4, y: 0.4, w: 0.2, h: 0.2 }, turn: 0, item: OverlayItem::Mark { shape: overlay::MarkShape::Dot, color: overlay::Ink::Black } };
        let mut job = job_with(Some(PasswordOptions { user: "x".into(), owner: String::new(), allow_print: true, allow_copy: true }), true);
        job.pages = vec![
            PageSpec { redactions: vec![markup::Redaction { rect: text, style: RedactStyle::Black }], ..page(0) },
            PageSpec { overlays: vec![mark], ..page(1) },
            PageSpec { crop: Some(Margins { top: 0.25, ..Default::default() }), ..page(2) },
        ];
        let out = dir.path().join("out");
        std::fs::create_dir(&out).unwrap();
        let mut options = PictureOptions { folder: out.display().to_string(), name: "../scan".into(), pages: vec![2, 0, 1], format: PictureFormat::Png, dpi: 144, quality: 90, grayscale: false };
        let emit = |_: &str, _: serde_json::Value| {};
        let report = run_picture_export(&emit, job.clone(), &options, &sources, &AtomicBool::new(false)).unwrap();
        let names: Vec<String> = report.outputs.iter().map(|o| Path::new(&o.path).file_name().unwrap().to_string_lossy().to_string()).collect();
        assert_eq!(names, ["scan-p01.png", "scan-p02.png", "scan-p03.png"]);

        let picture = |i: usize| image::open(&report.outputs[i].path).unwrap().to_luma8();
        let [boxed, marked, cropped] = [picture(0), picture(1), picture(2)];
        assert_eq!((boxed.width(), boxed.height()), (1224, 1584), "2 px per point");
        // The box is one flat colour, so no letter shows through it.
        let inside = image::imageops::crop_imm(&boxed, 124, 124, 310, 90).to_image();
        assert!(inside.pixels().all(|p| p.0[0] < 4), "the box is solid");
        assert!(image::imageops::crop_imm(&marked, 124, 124, 310, 90).to_image().pixels().any(|p| p.0[0] < 60), "the text shows on the other page");
        assert!(marked.get_pixel(612, 792).0[0] < 10, "the placed mark is there");
        assert_eq!(cropped.height(), 1188, "cropped");
        assert!(cropped.pixels().all(|p| p.0[0] > 200), "the text was cropped away");

        // A second run does not touch the first files.
        let before = std::fs::read(&report.outputs[0].path).unwrap();
        options.format = PictureFormat::Jpeg;
        std::fs::write(out.join("scan-p02.jpg"), b"mine").unwrap();
        let again = run_picture_export(&emit, job.clone(), &options, &sources, &AtomicBool::new(false)).unwrap();
        assert!(again.outputs[0].path.ends_with("scan-2-p01.jpg"), "{:?}", again.outputs);
        assert_eq!(std::fs::read(out.join("scan-p02.jpg")).unwrap(), b"mine");
        assert_eq!(std::fs::read(&report.outputs[0].path).unwrap(), before);

        options.pages = vec![1, 9];
        let one = run_picture_export(&emit, job.clone(), &options, &sources, &AtomicBool::new(false)).unwrap();
        assert!(one.outputs.len() == 1 && one.outputs[0].path.ends_with("-p02.jpg"), "named by its place: {:?}", one.outputs);
        let err = run_picture_export(&emit, job, &options, &sources, &AtomicBool::new(true)).unwrap_err();
        assert_eq!(err.code.as_deref(), Some("cancelled"));
        assert_eq!(std::fs::read_dir(&out).unwrap().count(), 8, "nothing left behind");
    }

    /// Pixelated redaction still removes the text; highlights keep it. Needs pdfium.
    #[test]
    fn pixelate_redaction_and_highlight_export() {
        use crate::pdf::geom::NormRect;
        use crate::pdf::markup::{Highlight, HighlightColor, Redaction};
        use crate::pdf::testutil::{page_texts, text_pdf_at};
        if !crate::pdf::renderer::init(None) {
            eprintln!("pdfium not available; skipping");
            return;
        }
        let dir = std::env::temp_dir().join(format!("pdf-anvil-markup-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("secret.pdf");
        text_pdf_at("IBAN AT611904300234573201", 72.0, 700.0, 20.0).save(&a).unwrap();
        let src = open_one(&a, None, 0).unwrap();
        let id = src.info.id.clone();
        let sources: HashMap<String, Arc<Source>> = [(id.clone(), Arc::new(src))].into_iter().collect();

        let secret = NormRect { x: 125.0 / 612.0, y: 1.0 - 725.0 / 792.0, w: 0.75, h: 40.0 / 792.0 };
        let marker = NormRect { x: 60.0 / 612.0, y: 1.0 - 725.0 / 792.0, w: 60.0 / 612.0, h: 40.0 / 792.0 };
        let mut job = job_with(None, true);
        job.pages = vec![PageSpec {
            source_id: id,
            page_index: 0,
            redactions: vec![Redaction { rect: secret, style: RedactStyle::Pixelate }],
            highlights: vec![Highlight { rect: marker, color: HighlightColor::Yellow }],
            ..Default::default()
        }];
        job.output_path = dir.join("out.pdf").display().to_string();
        let emit = |_: &str, _: serde_json::Value| {};
        let report = run_export(&emit, &job, &sources, &AtomicBool::new(false)).unwrap();
        assert_eq!(report.redaction.obscured, 1);
        assert_eq!(report.highlights, 1);
        assert!(report.redaction.glyphs_removed >= 19, "{:?}", report.redaction);

        let bytes = std::fs::read(dir.join("out.pdf")).unwrap();
        let out = Document::load_mem(&bytes).unwrap();
        let text = page_texts(&out).join("");
        assert!(text.starts_with("IBAN") && !text.contains("AT61"), "{text}");
        // The cover is a coarse block grid, not a full-resolution copy of the region.
        let grid = out
            .objects
            .values()
            .filter_map(|o| o.as_stream().ok())
            .find(|s| s.dict.get(b"Subtype").and_then(|v| v.as_name()).ok() == Some(b"Image".as_slice()))
            .expect("pixelated cover image");
        let (w, h) = (grid.dict.get(b"Width").unwrap().as_i64().unwrap(), grid.dict.get(b"Height").unwrap().as_i64().unwrap());
        let tile = crate::pdf::markup::PIXEL_TILE as i64;
        assert!(w % tile == 0 && h % tile == 0 && w / tile <= 100 && h / tile <= 10, "grid {w}x{h}");
        assert!(!grid.dict.get(b"Interpolate").unwrap().as_bool().unwrap());
        let content = String::from_utf8_lossy(&out.get_page_content(*out.get_pages().get(&1).unwrap())).to_string();
        assert!(content.contains("/AnvHL gs") && content.contains("0 0 0 rg"), "{content}");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Find -> boxes -> export leaves no trace of the term, on rotated and cropped pages of a
    /// font without widths. Needs pdfium.
    #[test]
    fn found_text_is_gone_after_export() {
        use crate::pdf::testutil::{drop_widths, page_texts, text_pdf};
        if !crate::pdf::renderer::init(None) {
            eprintln!("pdfium not available; skipping");
            return;
        }
        let dir = std::env::temp_dir().join(format!("pdf-anvil-find-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("letter.pdf");
        let line = "Hi Jane Willis, AT61 1904 3002 3457 3201 ok";
        let mut doc = text_pdf(&[line, line, line, "nothing"]);
        drop_widths(&mut doc);
        let ids: Vec<_> = doc.get_pages().values().copied().collect();
        doc.get_dictionary_mut(ids[1]).unwrap().set("Rotate", 90);
        doc.get_dictionary_mut(ids[2]).unwrap().set("CropBox", vec![50.into(), 100.into(), 600.into(), 750.into()]);
        doc.save(&a).unwrap();
        let src = Arc::new(open_one(&a, None, 0).unwrap());
        let id = src.info.id.clone();
        let targets = |n: u32| (0..n).map(|i| FindTarget { source_id: id.clone(), page_index: i, ocr_words: None }).collect::<Vec<_>>();

        let find = |kind, text: &str| find_in_sources(vec![(src.clone(), targets(4))], &search::Query { kind, text: text.into(), ..Default::default() }).unwrap();
        let names = find(search::SearchKind::Text, "jane willis");
        let ibans = find(search::SearchKind::Iban, "");
        assert_eq!(names.iter().map(|p| p.matches.len()).collect::<Vec<_>>(), [1, 1, 1, 0]);
        assert_eq!(ibans.iter().map(|p| p.matches.len()).collect::<Vec<_>>(), [1, 1, 1, 0]);
        assert!(names.iter().all(|p| p.searchable));

        let mut job = job_with(None, true);
        job.pages = (0..4)
            .map(|i| PageSpec {
                source_id: id.clone(),
                page_index: i as u32,
                redactions: [&names[i], &ibans[i]]
                    .iter()
                    .flat_map(|p| p.matches.iter().flat_map(|m| m.rects.clone()))
                    .map(|rect| markup::Redaction { rect, style: RedactStyle::Black })
                    .collect(),
                ..Default::default()
            })
            .collect();
        job.output_path = dir.join("out.pdf").display().to_string();
        let sources: HashMap<String, Arc<Source>> = [(id.clone(), src.clone())].into_iter().collect();
        run_export(&|_: &str, _: serde_json::Value| {}, &job, &sources, &AtomicBool::new(false)).unwrap();
        let out = Document::load(dir.join("out.pdf")).unwrap();
        for text in &page_texts(&out)[..3] {
            assert_eq!(text.replace(' ', ""), "Hi,ok", "only the matches are removed");
        }
        assert_eq!(page_texts(&out)[3], "nothing");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Placed items land where the UI showed them on rotated, turned, cropped and duplicated
    /// pages, even when the page leaves its own scaling behind. Needs pdfium.
    #[test]
    fn placed_items_land_where_they_were_shown() {
        use crate::pdf::geom::{Margins, NormRect};
        use crate::pdf::overlay::{Ink, MarkShape, Overlay};
        if !crate::pdf::renderer::init(None) {
            eprintln!("pdfium not available; skipping");
            return;
        }
        let dir = std::env::temp_dir().join(format!("pdf-anvil-place-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut doc = text_pdf(&[""]);
        let page = *doc.get_pages().get(&1).unwrap();
        content::set_page_content(&mut doc, page, b"Q q 2 0 0 2 40 40 cm".to_vec()).unwrap();
        doc.get_dictionary_mut(page).unwrap().set("Rotate", 90);
        doc.get_dictionary_mut(page).unwrap().set("CropBox", vec![50.into(), 100.into(), 550.into(), 700.into()]);
        let a = dir.join("a.pdf");
        doc.save(&a).unwrap();
        let src = open_one(&a, None, 0).unwrap();
        let id = src.info.id.clone();
        let sources: HashMap<String, Arc<Source>> = [(id.clone(), Arc::new(src))].into_iter().collect();
        let crop = Margins { top: 0.1, right: 0.0, bottom: 0.0, left: 0.2 };
        let mut job = job_with(None, true);
        // The same page four times, turned further each time.
        job.pages = [0, 90, 180, 270]
            .map(|rotation| PageSpec {
                source_id: id.clone(),
                rotation,
                crop: Some(crop),
                overlays: vec![Overlay {
                    rect: NormRect { x: 0.6, y: 0.3, w: 0.1, h: 0.1 },
                    turn: rotation,
                    item: OverlayItem::Mark { shape: MarkShape::Cross, color: Ink::Black },
                }],
                ..Default::default()
            })
            .to_vec();
        job.output_path = dir.join("out.pdf").display().to_string();
        let report = run_export(&|_: &str, _: serde_json::Value| {}, &job, &sources, &AtomicBool::new(false)).unwrap();
        assert_eq!(report.placed, 4);
        let bytes = std::fs::read(dir.join("out.pdf")).unwrap();
        for i in 0..4 {
            let img = renderer::render_page(&bytes, None, i, 800, 0).unwrap().to_luma8();
            let (w, h) = (img.width() as f32, img.height() as f32);
            let dark: Vec<(f32, f32)> = img.enumerate_pixels().filter(|p| p.2[0] < 128).map(|(x, y, _)| ((x as f32 + 0.5) / w, (y as f32 + 0.5) / h)).collect();
            let (cx, cy) = ((0.65 - 0.2) / 0.8, (0.35 - 0.1) / 0.9);
            let bb = Rect::from_points(&dark).expect("a cross");
            assert!((bb.x0 + bb.x1 - 2.0 * cx).abs() < 0.006 && (bb.y0 + bb.y1 - 2.0 * cy).abs() < 0.006, "page {i}: {bb:?}");
            assert!(bb.width() < 0.125 && bb.height() < 0.112 && bb.width() > 0.07, "page {i}: {bb:?}");
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A box removes what is under it from the page and from the items placed there.
    #[test]
    fn redaction_wins_over_placed_text() {
        use crate::pdf::geom::NormRect;
        use crate::pdf::overlay::{Ink, Overlay};
        use crate::pdf::testutil::page_texts;
        let dir = std::env::temp_dir().join(format!("pdf-anvil-win-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.pdf");
        text_pdf(&["SECRET"]).save(&a).unwrap();
        let src = open_one(&a, None, 0).unwrap();
        let id = src.info.id.clone();
        let sources: HashMap<String, Arc<Source>> = [(id.clone(), Arc::new(src))].into_iter().collect();
        let text = |y: f32, text: &str| Overlay { rect: NormRect { x: 0.12, y, w: 0.2, h: 0.03 }, turn: 0, item: OverlayItem::Text { text: text.into(), size_pt: 12.0, color: Ink::Black } };
        let mut job = job_with(None, true);
        job.pages = vec![PageSpec {
            source_id: id,
            redactions: vec![markup::Redaction { rect: NormRect { x: 0.1, y: 0.08, w: 0.4, h: 0.06 }, style: RedactStyle::Black }],
            overlays: vec![text(0.09, "covered"), text(0.5, "Grüße")],
            ..Default::default()
        }];
        job.output_path = dir.join("out.pdf").display().to_string();
        let report = run_export(&|_: &str, _: serde_json::Value| {}, &job, &sources, &AtomicBool::new(false)).unwrap();
        assert_eq!((report.redaction.glyphs_removed, report.placed), (6, 1));
        let out = Document::load(dir.join("out.pdf")).unwrap();
        // Only the five glyph codes of the free text are left, two bytes each.
        let printed = Content::decode(&out.get_page_content(*out.get_pages().get(&1).unwrap())).unwrap();
        let shown: usize = printed.operations.iter().filter(|o| o.operator == "TJ").flat_map(|o| o.operands[0].as_array().unwrap().iter()).filter_map(|o| o.as_str().ok()).map(|s| s.len()).sum();
        assert_eq!(shown, 10, "{:?}", page_texts(&out));

        job.pages[0].overlays[1] = text(0.5, "a漢b");
        job.overwrite = true;
        let err = run_export(&|_: &str, _: serde_json::Value| {}, &job, &sources, &AtomicBool::new(false)).unwrap_err();
        assert_eq!(err.code.as_deref(), Some("unsupported_text"));
        assert!(err.message.contains("page 1") && err.message.ends_with("漢"), "{}", err.message);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Values filled into a form are exported, and a box removes them from the form as well.
    #[test]
    fn filled_forms_export_and_redact() {
        use crate::pdf::geom::NormRect;
        use crate::pdf::testutil::form_pdf;
        let dir = std::env::temp_dir().join(format!("pdf-anvil-form-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.pdf");
        form_pdf().save(&a).unwrap();
        let src = open_one(&a, None, 0).unwrap();
        let id = src.info.id.clone();
        let sources: HashMap<String, Arc<Source>> = [(id.clone(), Arc::new(src))].into_iter().collect();
        if renderer::pdfium().is_ok() {
            // Both the value in the file and one just typed are found, on both pages.
            for (typed, text) in [(None, "old value"), (Some("Jürgen"), "jürgen")] {
                let values = typed.map(|t| ("person.name".to_string(), vec![t.to_string()])).into_iter().collect();
                let copy = Arc::new(searchable_form(&sources[&id], &values).unwrap());
                let targets = (0..2).map(|page_index| FindTarget { source_id: id.clone(), page_index, ocr_words: None }).collect();
                let query = search::Query { kind: search::SearchKind::Text, text: text.into(), ..Default::default() };
                let found = find_in_sources(vec![(copy, targets)], &query).unwrap();
                assert!(found.iter().all(|p| p.matches.len() == 1), "{found:?}");
            }
        }
        let mut job = job_with(None, true);
        job.pages = vec![PageSpec { source_id: id.clone(), ..Default::default() }];
        job.fields = HashMap::from([(id.clone(), forms::Values::from([("person.name".into(), vec!["Jürgen".into()]), ("choice".into(), vec!["b".into()])]))]);
        job.output_path = dir.join("out.pdf").display().to_string();
        job.overwrite = true;
        let run = |job: &ExportJob| {
            let report = run_export(&|_: &str, _: serde_json::Value| {}, job, &sources, &AtomicBool::new(false)).unwrap();
            (report, Document::load(dir.join("out.pdf")).unwrap())
        };
        let (_, out) = run(&job);
        let values = |d: &Document| forms::list(d).into_iter().map(|f| (f.key, f.values.concat())).collect::<Vec<_>>();
        assert_eq!(values(&out), [("person.name".into(), "Jürgen".to_string()), ("choice".into(), "b".into())]);

        job.pages[0].redactions = vec![markup::Redaction { rect: NormRect { x: 0.1, y: 0.05, w: 0.5, h: 0.1 }, style: RedactStyle::Black }];
        let (report, out) = run(&job);
        assert_eq!(report.redaction.annotations_removed, 1);
        assert_eq!(values(&out), [("choice".into(), "b".to_string())]);
        assert!(!out.objects.values().any(|o| format!("{o:?}").contains("person")), "nothing of the field is left");

        job.flatten_forms = true;
        let (report, out) = run(&job);
        assert_eq!(report.redaction.glyphs_removed, 6);
        assert!(!forms::has_form(&out) && !out.catalog().unwrap().has(b"AcroForm"));

        job.fields.get_mut(&id).unwrap().insert("person.name".into(), vec!["漢".into()]);
        let err = run_export(&|_: &str, _: serde_json::Value| {}, &job, &sources, &AtomicBool::new(false)).unwrap_err();
        assert_eq!(err.code.as_deref(), Some("unsupported_text"));
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Bookmarks follow their pages through reordering, merging and splitting, and a title never
    /// repeats what was redacted. Needs pdfium.
    #[test]
    fn bookmarks_follow_pages_and_keep_no_redacted_text() {
        use crate::pdf::geom::NormRect;
        use crate::pdf::testutil::image_pdf;
        if !renderer::init(None) {
            eprintln!("pdfium not available; skipping");
            return;
        }
        let dir = std::env::temp_dir().join(format!("pdf-anvil-marks-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let mark = |level, title: &str, page| Bookmark { level, title: title.into(), page, y: page.map(|_| 0.5), open: true };
        let a = dir.join("a.pdf");
        let mut doc = text_pdf(&["Dear Jane Willis", "two", "three"]);
        let bbox = Rect::new(0.0, 0.0, 612.0, 792.0);
        let at: Vec<_> = doc.get_pages().into_values().map(|page_id| assembler::AssembledPage { page_id, bbox, source_rotation: 0, total_rotation: 0 }).collect();
        outline::write(&mut doc, &[mark(0, "Letter to Jane Willis", Some(0)), mark(1, "Второе", Some(1)), mark(0, "Drei", Some(2))], |p| at.get(p as usize));
        doc.save(&a).unwrap();
        let b = dir.join("b.pdf");
        image_pdf(300, 300, 144.0).save(&b).unwrap();
        let (sa, sb) = (open_one(&a, None, 0).unwrap(), open_one(&b, None, 0).unwrap());
        assert_eq!(sa.info.bookmarks.len(), 3);
        let (ida, idb) = (sa.info.id.clone(), sb.info.id.clone());
        let sources: HashMap<String, Arc<Source>> = [(ida.clone(), Arc::new(sa)), (idb.clone(), Arc::new(sb))].into_iter().collect();
        let page = |id: &str, page_index| PageSpec { source_id: id.into(), page_index, ..Default::default() };
        let mut job = job_with(None, true);
        // Page 3 comes first, the picture second; page 2 is left out.
        job.pages = vec![page(&ida, 2), page(&idb, 0), page(&ida, 0)];
        job.bookmarks = vec![mark(0, "a", None), mark(1, "Letter to Jane Willis", Some(2)), mark(2, "Drei", Some(0)), mark(0, "b", Some(1))];
        job.output_path = dir.join("out.pdf").display().to_string();
        job.overwrite = true;
        let run = |job: &ExportJob| run_export(&|_: &str, _: serde_json::Value| {}, job, &sources, &AtomicBool::new(false));
        let marks = |file: &str| outline::read(&Document::load(dir.join(file)).unwrap()).into_iter().map(|b| (b.level, b.title, b.page, b.y.is_some())).collect::<Vec<_>>();
        let row = |level, title: &str, page, y| (level, title.to_string(), page, y);
        run(&job).unwrap();
        assert_eq!(marks("out.pdf"), [row(0, "a", None, false), row(1, "Letter to Jane Willis", Some(2), true), row(2, "Drei", Some(0), true), row(0, "b", Some(1), true)]);

        job.pages[2].redactions = vec![markup::Redaction { rect: NormRect { x: 0.2, y: 0.08, w: 0.6, h: 0.05 }, style: RedactStyle::Black }];
        let report = run(&job).unwrap();
        assert!(report.warnings.iter().any(|w| w.starts_with("1 bookmark title repeats")), "{:?}", report.warnings);
        assert_eq!(marks("out.pdf")[1], row(1, "Redacted", Some(2), false));
        let out = Document::load(dir.join("out.pdf")).unwrap();
        assert!(!out.objects.values().any(|o| format!("{o:?}").contains("Willis")));

        job.output_mode = OutputMode::Split;
        job.split_every = 2;
        run(&job).unwrap();
        assert_eq!(marks("out-p01-02.pdf"), [row(0, "a", None, false), row(1, "Drei", Some(0), true), row(0, "b", Some(1), true)]);
        assert_eq!(marks("out-p03.pdf"), [row(0, "a", None, false), row(1, "Redacted", Some(0), false)]);

        // Metadata is kept when asked to, but not without a word.
        job.output_mode = OutputMode::Merge;
        job.metadata = Some(MetadataFields { title: Some("For JANE  willis".into()), subject: Some("Letter".into()), ..Default::default() });
        let warned = |job: &ExportJob| run(job).unwrap().warnings.into_iter().filter(|w| w.contains("metadata still contains redacted text (title)")).count();
        assert_eq!(warned(&job), 1);
        job.bookmarks.clear();
        assert_eq!(warned(&job), 1);
        job.metadata = None;
        assert_eq!(warned(&job), 0);
        job.bookmarks = vec![mark(0, "a", None), mark(1, "Letter to Jane Willis", Some(2)), mark(2, "Drei", Some(0)), mark(0, "b", Some(1))];

        // A picture cannot be read: the user decides.
        job.output_mode = OutputMode::Merge;
        let old = std::fs::read(dir.join("out.pdf")).unwrap();
        job.pages[1].redactions = vec![markup::Redaction { rect: NormRect { x: 0.0, y: 0.0, w: 1.0, h: 1.0 }, style: RedactStyle::Black }];
        assert_eq!(run(&job).unwrap_err().code.as_deref(), Some("bookmark_check"));
        assert_eq!(std::fs::read(dir.join("out.pdf")).unwrap(), old);
        job.unchecked_bookmarks = Some(UncheckedBookmarks::Drop);
        assert_eq!(run(&job).unwrap().warnings.len(), 1);
        assert!(marks("out.pdf").is_empty());
        job.unchecked_bookmarks = Some(UncheckedBookmarks::Keep);
        run(&job).unwrap();
        assert_eq!(marks("out.pdf").iter().map(|m| m.1.as_str()).collect::<Vec<_>>(), ["a", "Redacted", "Drei", "b"]);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Jobs written before placed items and forms existed still mean the same.
    #[test]
    fn a_stamp_does_not_bring_back_what_is_redacted() {
        use crate::pdf::stamp::{tests::stamp, StampPosition};
        if !crate::pdf::renderer::init(None) {
            eprintln!("pdfium not available; skipping");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let run = |input: &str, output: &str, boxed: NormRect, change: &dyn Fn(&mut ExportJob)| {
            let src = open_one(&dir.path().join(input), None, 0).unwrap();
            let id = src.info.id.clone();
            let mut job = job_with(None, true);
            job.pages = vec![PageSpec { source_id: id.clone(), redactions: vec![markup::Redaction { rect: boxed, style: RedactStyle::Black }], ..Default::default() }, PageSpec { source_id: id.clone(), ..Default::default() }];
            job.output_path = dir.path().join(output).display().to_string();
            change(&mut job);
            run_export(&|_, _| {}, &job, &HashMap::from([(id, Arc::new(src))]), &AtomicBool::new(false)).unwrap();
            std::fs::read(dir.path().join(output)).unwrap()
        };
        let words = |pdf: &[u8]| -> Vec<String> {
            let doc = Document::load_mem(pdf).unwrap();
            let ids = doc.get_pages();
            let pages: Vec<_> = ids.values().map(|p| (content::page_box(&doc, *p), 0)).collect();
            ["SECRET", "Prüfung"].iter().map(|w| {
                let q: search::Query = serde_json::from_value(serde_json::json!({ "kind": "text", "text": w, "matchCase": true, "wholeWord": false })).unwrap();
                let pages: Vec<_> = pages.iter().enumerate().map(|(i, (bbox, rotation))| search::SearchPage { index: i as u32, bbox: *bbox, rotation: *rotation, words: None }).collect();
                format!("{:?}", search::search_pages(pdf, None, &pages, &q).unwrap().iter().map(|p| p.matches.len()).collect::<Vec<_>>())
            }).collect()
        };
        text_pdf(&["SECRET"]).save(dir.path().join("a.pdf")).unwrap();
        // A box over the text and most of the middle of the page.
        let big = NormRect { x: 0.05, y: 0.05, w: 0.9, h: 0.5 };
        let full = |job: &mut ExportJob| {
            job.stamp = Some(Stamp { opacity: 1.0, size: 1.0, ..stamp("Prüfung", StampPosition::Diagonal) });
            job.pages.truncate(1);
        };
        for limit in [None, Some(5_000_000)] {
            let pdf = run("a.pdf", if limit.is_some() { "fit.pdf" } else { "out.pdf" }, big, &|job| {
                full(job);
                job.max_bytes = limit;
            });
            assert_eq!(words(&pdf), ["[0]", "[1]"]);
            let img = renderer::render_page(&pdf, None, 0, 400, 0).unwrap().to_rgb8();
            let red = |y0: u32, y1: u32| img.enumerate_pixels().filter(|(_, y, p)| (y0..y1).contains(y) && p[0] > 150 && p[1] < 90).count();
            assert_eq!(red(img.height() * 6 / 100, img.height() * 54 / 100), 0, "the box stays solid");
            assert!(red(img.height() * 56 / 100, img.height()) > 100, "the stamp shows elsewhere");
        }

        // A stamped file can be redacted itself. The stamp is shared by both pages.
        std::fs::write(dir.path().join("b.pdf"), {
            let src = open_one(&dir.path().join("a.pdf"), None, 0).unwrap();
            let mut two = assembler::assemble(&HashMap::from([(src.info.id.clone(), src.doc.as_ref())]), &[0, 0].map(|_| PageSpec { source_id: src.info.id.clone(), ..Default::default() })).unwrap().0;
            let ids: Vec<_> = two.get_pages().into_values().collect();
            stamp::paint(&mut two, &ids, &stamp("Prüfung", StampPosition::Center), &[]).unwrap();
            let mut b = Vec::new();
            two.save_to(&mut b).unwrap();
            b
        }).unwrap();
        let pdf = run("b.pdf", "again.pdf", NormRect { x: 0.0, y: 0.3, w: 1.0, h: 0.4 }, &|job| job.pages[1].page_index = 1);
        assert_eq!(words(&pdf), ["[1, 1]", "[0, 1]"]);
    }

    /// A protected form is readable next to its counterpart. Needs pdfium.
    #[test]
    fn a_locked_form_can_be_shown_side_by_side() {
        if !crate::pdf::renderer::init(None) {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let (locked, out) = (dir.path().join("locked.pdf"), dir.path().join("out.pdf"));
        let mut form = crate::pdf::testutil::form_pdf();
        forms::fill(&mut form, &HashMap::from([("person.name".to_string(), vec!["Miller".to_string()])]));
        let pw = PasswordOptions { user: "sesame".into(), owner: String::new(), allow_print: true, allow_copy: true };
        std::fs::write(&locked, save_document(&mut form, &job_with(Some(pw), false)).unwrap()).unwrap();
        let src = open_one(&locked, Some("sesame"), 0).unwrap();
        let labels: Labels = serde_json::from_value(serde_json::json!({ "before": "A", "after": "B", "missingA": "", "missingB": "", "removed": "", "added": "", "visual": "" })).unwrap();
        let sheets: Vec<Sheet> = serde_json::from_value(serde_json::json!([{ "a": 0, "b": 1, "marksA": [{ "rect": { "x": 0.1, "y": 0.1, "w": 0.1, "h": 0.1 }, "visual": false }], "marksB": [], "note": "" }])).unwrap();
        let side = || side_by_side::Side { name: "form.pdf", doc: &src.doc };
        let mut bytes = Vec::new();
        side_by_side::build(&side(), &side(), &sheets, &labels).unwrap().save_to(&mut bytes).unwrap();
        write_file(&out, &bytes, false).unwrap();
        assert_eq!(write_file(&out, b"other", false).unwrap_err().code.as_deref(), Some("exists"));
        assert_eq!(std::fs::read(&out).unwrap(), bytes);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2, "nothing left behind");
        let pdf = crate::pdf::renderer::pdfium().unwrap().load_pdf_from_byte_slice(&bytes, None).unwrap();
        assert_eq!(pdf.pages().first().unwrap().text().unwrap().all().matches("Miller").count(), 2);
    }

    #[test]
    fn many_files_are_each_saved_and_bad_ones_reported() {
        use crate::pdf::testutil::{page_texts, with_metadata};
        let dir = tempfile::tempdir().unwrap();
        let (out, other) = (dir.path().join("out"), dir.path().join("other"));
        std::fs::create_dir_all(&out).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        let mut first = text_pdf(&["one", "two"]);
        with_metadata(&mut first);
        first.save(dir.path().join("a.pdf")).unwrap();
        text_pdf(&["three"]).save(other.join("a.pdf")).unwrap();
        std::fs::write(dir.path().join("broken.pdf"), b"%PDF-1.7 nothing here").unwrap();
        let pw = PasswordOptions { user: "sesame".into(), owner: String::new(), allow_print: true, allow_copy: true };
        std::fs::write(dir.path().join("locked.pdf"), save_document(&mut text_pdf(&["four"]), &job_with(Some(pw), false)).unwrap()).unwrap();
        // The name the first file would get is taken.
        std::fs::write(out.join("a-new.pdf"), b"mine").unwrap();
        let paths: Vec<String> = ["a.pdf", "broken.pdf", "locked.pdf", "gone.pdf", "other/a.pdf"].iter().map(|p| dir.path().join(p).display().to_string()).collect();
        let before: Vec<_> = paths.iter().map(|p| std::fs::read(p).ok()).collect();
        let options = ManyOptions {
            folder: out.display().to_string(),
            suffix: "/-new. ".into(),
            compression: None,
            max_bytes: Some(1_000_000),
            strip_metadata: true,
            page_numbers: Some(PageNumbers { position: Default::default(), start: 7, show_total: false, skip_first: false }),
            stamp: Some(crate::pdf::stamp::tests::stamp("Entwurf", crate::pdf::stamp::StampPosition::Diagonal)),
        };
        let seen = Mutex::new(Vec::new());
        let emit = |event: &str, v: serde_json::Value| {
            if event == "pdf://many-progress" {
                seen.lock().unwrap().push((v["file"].as_u64().unwrap(), !v["result"].is_null()));
            }
        };
        let r = run_many(&emit, &paths, &options, &AtomicBool::new(false)).unwrap();
        assert_eq!(*seen.lock().unwrap(), (0..5).flat_map(|i| [(i, false), (i, true)]).collect::<Vec<_>>());
        let names: Vec<_> = r.iter().map(|r| r.output.as_ref().map(|o| Path::new(&o.path).file_name().unwrap().to_string_lossy().to_string())).collect();
        assert_eq!(names, [Some("a-new-2.pdf".into()), None, None, None, Some("a-new-3.pdf".into())]);
        assert_eq!(r[2].error.as_ref().unwrap().code.as_deref(), Some("password"));
        assert!(r[1].error.is_some() && r[3].error.is_some());
        assert_eq!(std::fs::read(out.join("a-new.pdf")).unwrap(), b"mine");
        assert_eq!(paths.iter().map(|p| std::fs::read(p).ok()).collect::<Vec<_>>(), before, "the originals stay as they are");
        assert_eq!(std::fs::read_dir(&out).unwrap().count(), 3, "nothing else is left behind");
        let done = Document::load(out.join("a-new-2.pdf")).unwrap();
        assert!(page_texts(&done)[0].starts_with("one") && page_texts(&done)[1].ends_with('8'), "{:?}", page_texts(&done));
        assert_eq!(metadata::inspect(&done).found_count, 0);
        assert_eq!(Document::load(out.join("a-new-3.pdf")).unwrap().get_pages().len(), 1);

        // Cancelled during the first file: the others are not started.
        let abort = AtomicBool::new(false);
        let r = run_many(&|_, _| abort.store(true, Ordering::Relaxed), &paths, &options, &abort).unwrap();
        assert!(r.iter().all(|r| r.error.as_ref().is_some_and(|e| e.code.as_deref() == Some("cancelled"))));
        assert_eq!(std::fs::read_dir(&out).unwrap().count(), 3);
    }

    #[test]
    fn blank_pages_are_exported_and_kept_in_projects() {
        let dir = tempfile::tempdir().unwrap();
        let pdf = dir.path().join("a.pdf");
        text_pdf(&["one", "two"]).save(&pdf).unwrap();
        let open = [open_one(&pdf, None, 0).unwrap(), blank_source(842.0, 595.0, 1).unwrap()].map(Arc::new);
        let ids = [open[0].info.id.as_str(), open[1].info.id.as_str()];
        let sources: HashMap<String, Arc<Source>> = open.iter().map(|s| (s.info.id.clone(), s.clone())).collect();
        assert!(open[1].info.blank && open[1].info.pages[0].has_text);
        let mut job = job_with(None, true);
        job.pages = [(0, 0), (1, 0), (0, 1), (1, 0)].map(|(f, page_index): (usize, u32)| PageSpec { source_id: ids[f].into(), page_index, ..Default::default() }).into();
        job.output_path = dir.path().join("out.pdf").display().to_string();
        run_export(&|_, _| {}, &job, &sources, &AtomicBool::new(false)).unwrap();
        let out = Document::load(dir.path().join("out.pdf")).unwrap();
        let sizes: Vec<_> = out.get_pages().into_values().map(|p| content::page_box(&out, p)).map(|b| (b.width(), b.height())).collect();
        assert_eq!(sizes, [(612.0, 792.0), (842.0, 595.0), (612.0, 792.0), (842.0, 595.0)]);

        let none = serde_json::json!([]);
        let pages = serde_json::json!([project::tests::page(1, 0, none.clone(), none.clone())]);
        let path = dir.path().join("work.pdfanvil");
        project::write(&path, &describe(project::tests::job(&ids, pages, none, serde_json::json!({})), &sources).unwrap()).unwrap();
        let back = open_project_files(&project::read(&path).unwrap(), path.parent(), &HashMap::new(), 0);
        let blank = back[1].as_ref().ok().unwrap();
        assert!(blank.info.blank && blank.info.pages[0].width_pt == 842.0);
        assert!(back[0].is_ok());
    }

    #[test]
    #[ignore = "runs the installed LibreOffice"]
    fn office_files_come_back_in_projects_only_with_the_same_pages() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Letter.rtf");
        std::fs::write(&file, r"{\rtf1\ansi One\page Two}").unwrap();
        let src = Arc::new(open_file(&file, None, 0, Default::default()).unwrap());
        assert!(src.info.name == "Letter.rtf" && src.info.pages.len() == 2 && !src.info.picture);
        let none = serde_json::json!([]);
        let pages = serde_json::json!([project::tests::page(0, 1, none.clone(), none.clone())]);
        let job = project::tests::job(&[&src.info.id], pages, none, serde_json::json!({}));
        let mut project = describe(job, &HashMap::from([(src.info.id.clone(), src.clone())])).unwrap();
        let open = |p: &Project| open_project_files(p, None, &HashMap::new(), 0).remove(0).map(|s| s.info.pages.len()).map_err(|e| e.reason);
        assert_eq!(open(&project), Ok(2));
        project.files[0].pages = Some("other pages".into());
        assert_eq!(open(&project), Err(Reason::Relaid));
    }

    #[test]
    fn older_jobs_still_load() {
        let job: ExportJob = serde_json::from_str(r#"{"pages":[{"sourceId":"a","pageIndex":0}],"outputMode":"merge","outputPath":"x.pdf","compression":null,"metadata":null,"password":null}"#).unwrap();
        assert!(job.pages[0].overlays.is_empty() && job.images.is_empty() && job.fields.is_empty() && !job.flatten_forms);
        assert!(job.bookmarks.is_empty() && job.unchecked_bookmarks.is_none());
    }

    #[test]
    fn redaction_check_catches_text_left_under_a_box() {
        if !crate::pdf::renderer::init(None) {
            eprintln!("pdfium not available; skipping");
            return;
        }
        let mut doc = text_pdf(&["one", "SECRET"]);
        let far = Rect::new(300.0, 100.0, 400.0, 200.0);
        let on_text = Rect::new(60.0, 690.0, 215.0, 725.0);
        assert!(check_redactions(&mut doc, &[vec![far], vec![far]], &mut vec![]).is_ok());
        let err = check_redactions(&mut doc, &[vec![], vec![on_text]], &mut vec![]).unwrap_err();
        assert_eq!(err.code.as_deref(), Some("redaction_check"));
        assert!(err.message.contains("page 2"), "{}", err.message);
    }

    #[test]
    fn split_paths_are_numbered() {
        let p = split_paths(Path::new("/tmp/out.pdf"), 12, 1);
        assert_eq!(p[0], PathBuf::from("/tmp/out-p01.pdf"));
        assert_eq!(p[11], PathBuf::from("/tmp/out-p12.pdf"));
        let p = split_paths(Path::new("/tmp/out.pdf"), 11, 5);
        assert_eq!(p, ["/tmp/out-p01-05.pdf", "/tmp/out-p06-10.pdf", "/tmp/out-p11.pdf"].map(PathBuf::from));
        assert_eq!(split_ranges(3, u32::MAX), vec![1..=3u32; 1]);
        assert_eq!(split_ranges(2, 0), [1..=1, 2..=2]);
    }

    #[test]
    fn splits_into_numbered_chunks() {
        use crate::pdf::testutil::page_texts;
        let dir = std::env::temp_dir().join(format!("pdf-anvil-split-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("in.pdf");
        text_pdf(&["a", "b", "c"]).save(&a).unwrap();
        let src = open_one(&a, None, 0).unwrap();
        let id = src.info.id.clone();
        let sources: HashMap<String, Arc<Source>> = [(id.clone(), Arc::new(src))].into_iter().collect();
        let mut job = job_with(None, true);
        job.pages = (0..3).map(|i| PageSpec { source_id: id.clone(), page_index: i, ..Default::default() }).collect();
        job.output_mode = OutputMode::Split;
        job.split_every = 2;
        job.page_numbers = Some(PageNumbers { position: Default::default(), start: 1, show_total: true, skip_first: false });
        job.output_path = dir.join("out.pdf").display().to_string();
        let report = run_export(&|_: &str, _: serde_json::Value| {}, &job, &sources, &AtomicBool::new(false)).unwrap();
        assert_eq!(report.outputs.len(), 2);
        assert_eq!(page_texts(&Document::load(dir.join("out-p01-02.pdf")).unwrap()), ["a1 / 3", "b2 / 3"]);
        assert_eq!(page_texts(&Document::load(dir.join("out-p03.pdf")).unwrap()), ["c3 / 3"]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn jobs_without_the_newer_fields_still_load() {
        let job: ExportJob = serde_json::from_str(r#"{"pages":[],"outputMode":"split","outputPath":"x.pdf"}"#).unwrap();
        assert_eq!(job.split_every, 1);
        assert!(job.page_numbers.is_none());
    }
}
