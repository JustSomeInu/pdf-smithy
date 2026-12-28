//! Work in progress on disk: which files, which of their pages, and what was done to them.
//!
//! The files themselves are only referred to. Passwords are never written, and neither is text
//! that is being redacted: no OCR results, no search terms, nothing the user typed into a place
//! under a box, and no typed title that repeats what a box covers.
//!
//! `unfinished.json` follows the open workspace. At the next start it becomes `previous.json`,
//! which is offered until it is restored or discarded.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::error::{ApiError, ApiResult};
use crate::pdf::forms::{FormField, Values};
use crate::pdf::geom::{Margins, NormRect};
use crate::pdf::markup::{Highlight, Redaction};
use crate::pdf::overlay::{Overlay, OverlayItem};
use crate::pdf::picture::PictureLayout;

const FORMAT: u32 = 1;
const MAX_BYTES: u64 = 100_000_000;

/// The workspace as the frontend sends it.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveJob {
    pub files: Vec<SaveFile>,
    pages: Vec<Page>,
    bookmarks: Vec<Mark>,
    settings: Value,
    output_path: String,
    images: HashMap<String, StoredImage>,
    /// What the frontend already left out.
    left_out: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveFile {
    pub source_id: String,
    pub fields: Values,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    /// Format of this file. Absent in files that are something else.
    #[serde(rename = "pdfAnvilProject")]
    format: u32,
    saved_at: u64,
    pub files: Vec<FileRef>,
    pub pages: Vec<Page>,
    bookmarks: Vec<Mark>,
    settings: Value,
    output_path: String,
    /// Signature pictures the user has chosen to keep on this computer.
    images: HashMap<String, StoredImage>,
    pub left_out: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileRef {
    pub path: String,
    pub name: String,
    pub size: u64,
    pub sha256: String,
    /// Set for photos and scans.
    pub layout: Option<PictureLayout>,
    /// Size in points of an empty page, which has no file.
    #[serde(default)]
    pub blank: Option<[f32; 2]>,
    /// Of Word, Excel and PowerPoint files: `office::fingerprint` of the PDF made of them.
    #[serde(default)]
    pub pages: Option<String>,
    /// Form fields the user has filled in.
    #[serde(default)]
    pub fields: Values,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    pub file: usize,
    pub page_index: u32,
    pub rotation: i32,
    pub redactions: Vec<Redaction>,
    pub highlights: Vec<Highlight>,
    pub placed: Vec<Overlay>,
    pub crop: Option<Margins>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Mark {
    level: u32,
    /// Only titles the user has typed.
    title: Option<String>,
    /// The bookmark of a file it was taken from, as (file, place).
    from: Option<(usize, usize)>,
    /// The file it is the heading of.
    heading: Option<usize>,
    /// Place in `pages`.
    page: Option<usize>,
    y: Option<f32>,
    open: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredImage {
    url: String,
    w: f32,
    h: f32,
}

/// What the offer to restore says.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Offer {
    saved_at: u64,
    pages: usize,
    files: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Reason {
    Missing,
    Changed,
    Locked,
    Unreadable,
    /// A Word, Excel or PowerPoint file that no longer gives the same pages.
    Relaid,
    /// There is no office program for it.
    NoOffice,
}

/// A file of a project that cannot be used as it is.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Problem {
    pub file: usize,
    pub name: String,
    pub path: String,
    pub reason: Reason,
}

pub fn hash(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

impl FileRef {
    /// Finds the file where it was or next to the project, and checks that it is the same.
    pub fn locate(&self, folder: Option<&Path>) -> Result<PathBuf, Reason> {
        let beside = folder.and_then(|f| Some(f.join(Path::new(&self.name).file_name()?)));
        let mut reason = Reason::Missing;
        for path in std::iter::once(PathBuf::from(&self.path)).chain(beside).filter(|p| p.is_file()) {
            let same = std::fs::metadata(&path).is_ok_and(|m| m.len() == self.size) && std::fs::read(&path).is_ok_and(|b| hash(&b) == self.sha256);
            if same {
                return Ok(path);
            }
            reason = Reason::Changed;
        }
        Err(reason)
    }
}

/// A project of the workspace. Form fields are added with `keep_fields`.
pub fn new(job: &SaveJob, file: impl Fn(usize) -> FileRef) -> Project {
    let mut settings = job.settings.clone();
    if let Some(s) = settings.as_object_mut() {
        s.remove("password");
    }
    Project {
        format: FORMAT,
        saved_at: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0),
        files: (0..job.files.len()).map(file).collect(),
        pages: job.pages.iter().filter(|p| p.file < job.files.len()).cloned().collect(),
        bookmarks: job.bookmarks.clone(),
        settings,
        output_path: job.output_path.clone(),
        images: job.images.clone(),
        left_out: job.left_out.clone(),
    }
}

fn touches(a: &NormRect, b: &NormRect) -> bool {
    a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
}

/// A box of the turned page on the page as it is in its file.
fn unturned(r: &NormRect, rotation: i32) -> NormRect {
    let mut r = *r;
    for _ in 0..(-rotation).div_euclid(90).rem_euclid(4) {
        r = NormRect { x: 1.0 - (r.y + r.h), y: r.x, w: r.h, h: r.w };
    }
    r
}

impl Project {
    fn note(&mut self, what: &str) {
        if !self.left_out.iter().any(|l| l == what) {
            self.left_out.push(what.into());
        }
    }

    /// Takes over the values of a file's form, but not of fields with a box over them.
    pub fn keep_fields(&mut self, file: usize, values: &Values, fields: &[FormField]) {
        let covered = |f: &FormField| {
            f.widgets.iter().any(|w| {
                self.pages.iter().filter(|p| p.file == file && p.page_index == w.page_index).any(|p| p.redactions.iter().any(|r| touches(&unturned(&r.rect, p.rotation), &w.rect)))
            })
        };
        let (kept, dropped): (Values, Values) =
            values.clone().into_iter().partition(|(key, _)| fields.iter().any(|f| &f.key == key) && !fields.iter().any(|f| &f.key == key && covered(f)));
        self.files[file].fields = kept;
        if !dropped.is_empty() {
            self.note("coveredText");
        }
    }

    /// Placed texts under a box.
    pub fn drop_covered_items(&mut self) {
        let mut dropped = false;
        for p in &mut self.pages {
            let boxes = &p.redactions;
            p.placed.retain(|o| {
                let keep = !matches!(o.item, OverlayItem::Text { .. }) || !boxes.iter().any(|r| touches(&r.rect, &o.rect));
                dropped |= !keep;
                keep
            });
        }
        if dropped {
            self.note("coveredText");
        }
    }

    fn metadata_edits(&mut self) -> Option<&mut serde_json::Map<String, Value>> {
        self.settings.get_mut("metadataEdits")?.as_object_mut()
    }

    fn stamp_text(&mut self) -> Option<&mut Value> {
        self.settings.get_mut("stamp")?.get_mut("text")
    }

    pub fn has_typed_texts(&mut self) -> bool {
        self.bookmarks.iter().any(|b| b.title.is_some()) || self.metadata_edits().is_some_and(|m| !m.is_empty()) || self.stamp_text().is_some_and(|t| t.as_str().is_some_and(|t| !t.is_empty()))
    }

    /// Bookmark titles, document properties and the stamp the user has typed, if `telling` says so.
    pub fn drop_typed_texts(&mut self, telling: impl Fn(&str) -> bool) {
        let mut dropped = false;
        for b in &mut self.bookmarks {
            if b.title.as_deref().is_some_and(&telling) {
                b.title = None;
                dropped = true;
            }
        }
        if let Some(edits) = self.metadata_edits() {
            edits.retain(|_, v| {
                let keep = !v.as_str().is_some_and(&telling);
                dropped |= !keep;
                keep
            });
        }
        if let Some(text) = self.stamp_text().filter(|t| t.as_str().is_some_and(&telling)) {
            *text = "".into();
            dropped = true;
        }
        if dropped {
            self.note("typedText");
        }
    }
}

fn folder() -> ApiResult<PathBuf> {
    dirs::data_local_dir().map(|d| d.join("pdf-anvil")).ok_or_else(|| ApiError::new("The app's data folder was not found"))
}

pub fn unfinished_path() -> ApiResult<PathBuf> {
    Ok(folder()?.join("unfinished.json"))
}

pub fn previous_path() -> ApiResult<PathBuf> {
    Ok(folder()?.join("previous.json"))
}

/// At the start of the app, what was unfinished becomes what is offered.
pub fn start() -> ApiResult<()> {
    turn_over(&unfinished_path()?, &previous_path()?)
}

fn turn_over(unfinished: &Path, previous: &Path) -> ApiResult<()> {
    if unfinished.exists() {
        std::fs::rename(unfinished, previous)?;
    }
    Ok(())
}

pub fn remove(path: &Path) -> ApiResult<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

/// Writes a file only this user can read.
pub fn write(path: &Path, content: &impl Serialize) -> ApiResult<()> {
    use std::io::Write;
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".anvil-tmp");
    let tmp = path.with_file_name(name);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let written = options.open(&tmp).and_then(|mut f| {
        f.write_all(&serde_json::to_vec(content)?)?;
        f.sync_all()
    });
    written.and_then(|_| std::fs::rename(&tmp, path)).inspect_err(|_| drop(std::fs::remove_file(&tmp)))?;
    Ok(())
}

pub fn read(path: &Path) -> ApiResult<Project> {
    let broken = || ApiError::with_code("This is not a project of PDF Smithy", "project");
    if std::fs::metadata(path)?.len() > MAX_BYTES {
        return Err(broken());
    }
    let mut project: Project = serde_json::from_slice(&std::fs::read(path)?).map_err(|_| broken())?;
    if project.format > FORMAT {
        return Err(ApiError::with_code("This project was saved by a newer version of PDF Smithy", "project"));
    }
    let (files, pages) = (project.files.len(), project.pages.len());
    project.pages.iter_mut().for_each(|p| p.rotation = p.rotation.div_euclid(90).rem_euclid(4) * 90);
    let sound = project.pages.iter().all(|p| p.file < files)
        && project.bookmarks.iter().all(|b| b.page.is_none_or(|p| p < pages) && b.heading.is_none_or(|f| f < files) && b.from.is_none_or(|(f, _)| f < files))
        && project.images.values().all(|i| i.url.starts_with("data:image/"));
    if sound { Ok(project) } else { Err(broken()) }
}

/// The offer for a saved project, or `None` if there is nothing (readable) to restore.
pub fn offer(path: &Path) -> Option<Offer> {
    let p = read(path).ok().filter(|p| !p.pages.is_empty())?;
    let used: std::collections::HashSet<usize> = p.pages.iter().map(|p| p.file).collect();
    Some(Offer { saved_at: p.saved_at, pages: p.pages.len(), files: used.len() })
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use serde_json::json;

    pub fn job(source_ids: &[&str], pages: Value, bookmarks: Value, settings: Value) -> SaveJob {
        let files: Vec<Value> = source_ids.iter().map(|id| json!({ "sourceId": id, "fields": {} })).collect();
        serde_json::from_value(json!({ "files": files, "pages": pages, "bookmarks": bookmarks, "settings": settings, "outputPath": "/out.pdf", "images": {}, "leftOut": [] })).unwrap()
    }

    pub fn page(file: usize, page_index: u32, redactions: Value, placed: Value) -> Value {
        json!({ "file": file, "pageIndex": page_index, "rotation": 0, "redactions": redactions, "highlights": [], "placed": placed, "crop": null })
    }

    fn file(path: &Path, bytes: &[u8]) -> FileRef {
        std::fs::write(path, bytes).unwrap();
        FileRef { path: path.display().to_string(), name: path.file_name().unwrap().to_string_lossy().into(), size: bytes.len() as u64, sha256: hash(bytes), layout: None, blank: None, pages: None, fields: Values::new() }
    }

    #[test]
    fn unfinished_work_is_offered_at_the_next_start_until_it_is_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let (now, before) = (dir.path().join("app/unfinished.json"), dir.path().join("app/previous.json"));
        assert_eq!(offer(&before), None);
        turn_over(&now, &before).unwrap();
        let settings = json!({ "dpi": 110, "password": { "user": "hunter2", "owner": "" } });
        let p = new(&job(&["a"], json!([page(0, 0, json!([]), json!([])), page(0, 0, json!([]), json!([]))]), json!([]), settings), |_| file(&dir.path().join("a.pdf"), b"%PDF"));
        write(&now, &p).unwrap();
        assert!(!std::fs::read_to_string(&now).unwrap().contains("hunter2") && !std::fs::read_to_string(&now).unwrap().contains("password"));
        assert_eq!(offer(&before), None, "the running session is not offered to itself");
        turn_over(&now, &before).unwrap();
        let found = offer(&before).unwrap();
        assert_eq!((found.pages, found.files, now.exists()), (2, 1, false));
        turn_over(&now, &before).unwrap();
        assert!(offer(&before).is_some(), "still there when nothing new was done");
        remove(&before).unwrap();
        remove(&before).unwrap();
        assert_eq!(offer(&before), None);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            write(&now, &p).unwrap();
            assert_eq!(std::fs::metadata(&now).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }

    #[test]
    fn missing_and_changed_files_are_told_apart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.pdf");
        let r = file(&path, b"original");
        assert_eq!(r.locate(None), Ok(path.clone()));
        std::fs::write(&path, b"modified").unwrap();
        assert_eq!(r.locate(None), Err(Reason::Changed), "same length, other content");
        std::fs::remove_file(&path).unwrap();
        assert_eq!(r.locate(None), Err(Reason::Missing));
        // Moved together with its project.
        let other = tempfile::tempdir().unwrap();
        std::fs::write(other.path().join("a.pdf"), b"original").unwrap();
        assert_eq!(r.locate(Some(other.path())), Ok(other.path().join("a.pdf")));
    }

    #[test]
    fn texts_under_boxes_are_not_written() {
        let over = json!([{ "x": 0.1, "y": 0.1, "w": 0.3, "h": 0.1, "style": "black" }]);
        let text = |text: &str, x: f32| json!({ "x": x, "y": 0.12, "w": 0.1, "h": 0.05, "turn": 0, "kind": "text", "text": text, "sizePt": 11.0, "color": "black" });
        let placed = json!([text("under", 0.15), text("beside", 0.6)]);
        let marks = json!([
            { "level": 0, "title": "About Smith", "from": null, "heading": null, "page": 0, "y": null, "open": true },
            { "level": 0, "title": "Summary", "from": null, "heading": null, "page": 0, "y": null, "open": true },
        ]);
        let settings = json!({ "metadataEdits": { "title": "Smith file", "author": "Me" }, "stamp": { "kind": "text", "text": "For Smith" } });
        let mut p = new(&job(&["a"], json!([page(0, 0, over, placed)]), marks, settings), |_| FileRef { path: "/a.pdf".into(), name: "a.pdf".into(), size: 0, sha256: String::new(), layout: None, blank: None, pages: None, fields: Values::new() });
        p.drop_covered_items();
        assert!(p.has_typed_texts());
        p.drop_typed_texts(|t| t.contains("Smith"));
        let text = serde_json::to_string(&p).unwrap();
        assert!(!text.contains("Smith") && !text.contains("under"), "{text}");
        assert!(text.contains("beside") && text.contains("Summary") && text.contains("\"author\":\"Me\""));
        assert_eq!(p.left_out, ["coveredText", "typedText"]);
    }

    #[test]
    fn other_files_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.pdfanvil");
        let mut good = serde_json::to_value(new(&job(&["a"], json!([page(0, 0, json!([]), json!([]))]), json!([]), json!({})), |_| file(&dir.path().join("a.pdf"), b"x"))).unwrap();
        let read_back = |v: &Value| {
            std::fs::write(&path, v.to_string()).unwrap();
            read(&path).map_err(|e| e.message)
        };
        assert!(read_back(&good).is_ok());
        assert!(read_back(&json!({ "files": [] })).is_err());
        good["pages"][0]["file"] = json!(7);
        assert!(read_back(&good).is_err(), "points outside the project");
        good["pages"][0]["file"] = json!(0);
        good["pdfAnvilProject"] = json!(99);
        assert!(read_back(&good).unwrap_err().contains("newer version"));
    }
}
