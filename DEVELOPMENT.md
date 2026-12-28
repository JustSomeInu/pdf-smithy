# PDF Smithy

## Project Overview
PDF Smithy is a fast, 100% offline PDF assembler, compressor, redactor, and OCR utility built with **Rust + Tauri v2** and **React + TypeScript**. It follows an industrial dark-mode desktop design modeled after Download Smithy, featuring a persistent **`SIMPLE | ADVANCED`** mode toggle, pure-Rust structural PDF manipulation, instant visual page thumbnails, true content redaction, local OCR text-layer injection, and self-contained cross-platform GitHub Actions releases.

## Tech Stack
- **Backend (Rust 2021 + Tauri v2):**
  - `pdfium-render`: Fast multi-page thumbnail rendering, high-DPI page inspection, and text extraction (bundles `pdfium` dynamic library cleanly per target OS).
  - `lopdf`: Pure-Rust PDF object graph manipulation (merging, splitting, page reordering, rotation, deletion, metadata/XMP wiping, stream recompression, and redaction).
  - `image` + `jpeg-encoder` + `flate2`: Embedded XObject raster image downsampling and recompression without rasterizing crisp vector text or fonts.
  - `ocrs` + `rten`: Pure-Rust offline OCR engine for injecting invisible searchable text layers (`3 Tr`) onto scanned pages. `ocrs` always detects the text lines; they are read either by the `ocrs` recognizer (`English`) or by PaddleOCR's PP-OCRv5 Latin recognizer run on `rten` (`Deutsch + Latin`: ä ö ü ß and other Latin-script languages). Both are ONNX models downloaded once into the user cache; the Latin files are pinned to one revision and SHA-256-checked.
  - `rayon` + `tokio`: Parallel page thumbnail rendering and batch processing.
  - `serde` / `serde_json`: Typed IPC payloads.
- **Frontend (React 18 + TypeScript + Vite + Tailwind CSS):**
  - `@dnd-kit/core` + `@dnd-kit/sortable`: Smooth drag-and-drop page reordering across merged PDFs.
  - `@tanstack/react-virtual`: Virtualized page grid capable of handling 500+ page documents without lag.
  - `lucide-react`: Crisp 1.5px stroke monochrome icons.

## Architecture & PDF Pipeline Constraints
1. **100% Offline & Zero External CLI Tools:** Never shell out to `ghostscript`, `qpdf`, `pdftk`, or `tesseract`. All PDF parsing, compression, redaction, and OCR must execute natively in Rust. The one exception is making a PDF of Word, Excel and PowerPoint files (`office.rs`): only an office program lays them out faithfully, and bundling one would add several hundred MB.
2. **Vector-Safe Smart Compression:** When compressing a PDF, traverse `lopdf` image `XObject` streams (`Subtype /Image`), decode oversized raster images exceeding the target DPI, downsample/re-encode them (`JPEG` for photos, `Flate` for 1-bit/indexed graphics), and replace the stream in-place—preserving selectable vector text and bookmarks untouched.
3. **True Destructive Redaction:** Redaction boxes must never be simple visual black rectangles drawn on top of text. When redacting a region on a page, strip intersecting text operators (`Tj`, `TJ`, `'`, `"`) and vector/image objects within the bounding box (or selectively burn the redacted page region) before drawing the opaque `#000000` redaction mask so sensitive text cannot be copied or extracted from the underlying PDF stream. Before anything is written, the result is read back through `pdfium`; if a character still lies under a box, the export fails and no file is written.
4. **Non-Blocking Rendering & Progress:** Generate page thumbnails asynchronously in a `rayon` worker pool and stream them to the frontend incrementally (`pdf://thumb-ready`) so large PDFs open instantaneously. Support cancellation via an `AtomicBool` abort flag.
5. **Non-Destructive Output Defaults:** Never overwrite source files by default. Export to a user-chosen path or sibling file (`<name>-anvil.pdf`) with explicit collision handling.

## UI / UX Design System (Strict Industrial Dark Mode)
- **Color Palette:**
  - App Background: `#0B0D10`
  - Panel / Surface: `#12151B`
  - Hover / Selected Card: `#1A1F29`
  - Borders: `#1F242E` (`1px solid`)
  - Primary Text: `#E6EAF0`
  - Secondary / Muted Text: `#98A2B1`, hints `#717C8C`
  - Accent (Active Controls): `#FF5B52`, as in the icon
  - Status Healthy / Size Saved: `#10B981`
  - Status Warning (Scanned / Unsearchable / Metadata Found): `#F59E0B`
  - Status Error / Redaction Active: `#FF5AA5` (pink, apart from the red accent)
- **Typography & Density:**
  - Use `JetBrains Mono` / monospace with `font-variant-numeric: tabular-nums` for page indices (`01 / 24`), paper dimensions (`210×297 mm`), effective image DPI, byte sizes (`18.4 MB → 1.9 MB`), and reduction percentages (`-89.7%`).
  - Use `Inter` / system-ui for labels and controls.
  - `4px` border radii for controls and `6px` for panels, no text under `11px`, zero decorative gradients, zero drop shadows.

## Functional Modes (`SIMPLE` vs `ADVANCED`)
The top toolbar contains a persistent segmented toggle switching between **`SIMPLE`** and **`ADVANCED`** views over the active workspace pages.

### Top Toolbar (Always Visible)
- `Add files` button (PDFs, JPEG, PNG, Word, Excel and PowerPoint files; multi-file merge and full-window drag-and-drop), `Clear` button, `Undo` / `Redo` buttons (`Ctrl/Cmd+Z`, `Ctrl/Cmd+Shift+Z`) for every edit of the page list and the bookmarks.
- `Compare` button (icon only in narrow windows).
- Quick Preset dropdown (`For e-mail (under 5 MB)`, `Merge and remove document details`, `Make scans searchable (OCR)`, `One file per page`, `Archive without quality loss`).
- Document Summary Pill (`Total Pages`, `Input Size`, `Scanned Warnings`, in Advanced also `Metadata`).
- `SIMPLE | ADVANCED` segmented toggle.

### 1. Simple Mode (Default — Visual Page Assembler & 1-Click Shrink)
- **Visual Page Thumbnail Grid:**
  - Displays draggable page cards with color-coded source file badges, page number, page size (`A4` / `Letter`), `Scanned` badge if no text layer exists, and quick hover actions (`Rotate 90°`, `Duplicate`, `Delete`).
  - Multi-select support (`Shift+Click`, `Ctrl/Cmd+Click`, `Select All`, `Select Even/Odd`, typed ranges such as `1-3, 7, 10-`) for bulk rotation or deletion.
- **Streamlined Control Strip:**
  - **Result:** `Merge` (one PDF) | `Split` (one file per page, or files of N pages) | `Extract` (selected pages)
  - **Compression:** `Off` | `Balanced` (150 DPI / Q80) | `Small` (110 DPI / Q65), and a largest file size (`Any size`, `Under 10 MB` …)
  - **Privacy & Search Toggles:**
    - `Remove document details` (Info, XMP; enabled by default).
    - `Make scans searchable` (runs offline OCR on pages lacking text); its language select (`English` | `Deutsch + Latin`) shows while it is on.
- **Action Footer:** Live size comparison (`Input Size → Output Size | -XX%`), Output Path selector, and **`Export PDF`** / **`Cancel`** button.

### 2. Advanced Mode (Redaction Canvas, OCR Inspector & Deep Stream Tuning)
- **Interactive High-DPI Page Canvas & Redaction Tool:**
  - Selecting a page opens a zoomable (`Fit`, `100%`, `200%`) interactive viewer with toolbar modes:
    - `Pan / Inspect`
    - `Redact Area` (draw redaction boxes across any page; lists active redactions per page with one-click remove and preview toggle)
    - `Fill & Sign` (place text, the date, check marks and a signature picture on any page; move, resize, edit, delete)
    - `Crop Margins` (apply symmetric or custom margin crop to current page or all pages)
- **Remembered choices (`lib/saved.ts`, `choices.rs`):** mode, language and the like are kept in the webview `localStorage` and copied to `config.json` in the config folder (`pdf-anvil`) with every change. Smithy Hub backs that file up; at the start it goes before the `localStorage`. A new choice needs a line in `KEPT` and must be stored with `keep()`.
- **Fill & Sign:** items are stored in the displayed frame of their page and turn with it. They are painted after redaction and its read-back check, in the embedded Inter font the UI also draws them with, so the preview and the PDF match. A redaction box wins over placed items: letters and pixels under it are not written. Signatures are drawn or imported (PNG/JPEG) pictures, kept for the session unless the user ticks `Remember on this computer` (webview `localStorage`, and never in `config.json`). Never call them a digital, certificate-based or legally binding signature.
- **PDF forms:** with the `Fill & Sign` tool, text, check box, radio, combo and list fields of the PDF can be filled in on the page. Values are written into a copy of the source before anything else runs (`forms.rs`), so redaction, pixelation, OCR and Find & Redact see them. The assembler rebuilds `/AcroForm` from the widgets on the exported pages; duplicates get their own field names. Fields can stay fillable (default) or be flattened into page content before redaction. A box over a field removes the field and its value. Signature, password, file and push-button fields are not filled in; a form's scripts at document level (`/CO`, XFA) are dropped.
- **Find & Redact:** search all pages for typed text, e-mail addresses, IBANs or card numbers (checksum-validated), review the matches and turn them into redaction boxes. Pages without readable text are reported as not searched; recognized OCR text is searched too.
- **Bookmarks (`outline.rs`, `lib/bookmarks.ts`):** the outlines of the opened files are editable (add, rename, nest, reorder, delete, point at another page) and written anew into every output file, each with the bookmarks of its own pages.
  - A bookmark goes with its page: deleting, splitting or extracting drops it and moves what was nested below it up. A copy of the page stands in for it.
  - With more than one file, each gets a heading. It is called by the file name, or `Part 1`, `Part 2` … while `Remove document details` is on, unless the user names it. Other titles are content and stay; `Remove document details` does not touch them.
  - Only title, page and height are carried over. Never copy colours, actions, named destinations or structure links from an old outline.
  - With redactions, the text under all boxes is read before it is removed (`covered.rs`), and a title that repeats it is exported as `Redacted`, with a warning. If a box covers something unreadable (a scan) or pdfium is missing, the export stops with `bookmark_check` and the UI asks whether to keep the bookmarks or leave them out. Bookmarks to redacted pages open them at the top.
- **Page Numbers:** optionally print `3` or `3 / 12` on exported pages (position, start number, skip first page).
- **Stamp (`stamp.rs`, `lib/stamp.ts`):** a line of text or a PNG/JPEG logo on all or some exported pages (positions in the current order). One form object is shared by all pages. It is painted after the redaction check and leaves out the redaction boxes. The preview follows the same placing rules; change both together. A project keeps the stamp with its logo, but not a text that repeats what a box covers.
- **Granular Compression & Optimization Controls:**
  - Target image DPI cap (`72`–`300 DPI`), JPEG re-encode quality (`1–100`), `Convert images to grayscale`, `Remove comments and form fields`, and `Clean up unused parts`.
- **Offline OCR & Text Layer Drawer:**
  - Pick the OCR language (`English` | `Deutsch + Latin`), run OCR on the current page or all scanned pages, inspect recognized text side-by-side, and inject invisible searchable text (`3 Tr`, WinAnsi-encoded so umlauts, ß and € stay searchable) while keeping the original scanned appearance intact.
- **Metadata & Security Inspector:**
  - Inspect and edit/wipe `Title`, `Author`, `Subject`, `Keywords`, `Creator`, `Producer`, and timestamps.
  - Optional AES-256 User/Owner password protection and permission flags (print/copy restrictions) or password decryption for unlocked files.

- **Photos and scans (`picture.rs`):** JPEG and PNG become a page (A4 with 10 mm margin by default; Letter or the photo's own size). JPEG data is kept as it is, turned by its EXIF orientation; EXIF, XMP and trailers are dropped. Changing the page size moves only photos with nothing on them yet.
- **Word, Excel and PowerPoint files (`office.rs`):** an installed program makes the PDF: Word / Excel / PowerPoint (Windows, through PowerShell), LibreOffice (everywhere), Pages / Numbers / Keynote (macOS, AppleScript). The next one is tried when one fails. It gets a copy in a folder of its own that is deleted afterwards; the original is never touched. LibreOffice runs with its own profile: no macros, no fetching of linked files from the internet. Spreadsheets keep the page setup of the file, as when printed. One file at a time, three minutes at most. Projects keep a fingerprint of the pages: if the file is laid out differently now, it is reported and not used, because redaction boxes would cover something else.
- **Blank pages:** `add_blank_page` makes a source of one empty page without a file (`blank`, empty path). Everything else treats it like any page; projects keep only its size. The new page is as big as the page before it as shown, with its turn and crop.
- **Pages as pictures:** PNG or JPEG of the finished pages, through the same pipeline as the export, so redactions and crops hold. `send_pictures` passes the last ones on to Image Smithy, never a path from the frontend.
- **When finished:** sound, open folder, sleep; all off by default. `onFinish` / `maySleep` in `lib/finish.ts` decide: never sleep after a failure, a cancel, or with new work. Never call sleep in tests.

### Many files (`export_many`, `ManyFiles.tsx`)
- Runs `run_export` for each file on its own, with all pages and bookmarks. Names get a suffix and a number when taken; nothing is overwritten. A file that is locked, broken or trips up a library is reported and the rest goes on. Cancel stops after the current step and keeps finished files.

### Fit under a size (`fit_document`)
- Only pictures get coarser, step by step, and the finished file is measured (MB = 1,000,000 bytes). The best version that fits is written; if none does, the smallest, with a warning that names its size.

### Unfinished work and projects (`project.rs`, `lib/project.ts`, `lib/unfinished.ts`)
- `unfinished.json` in the app's data folder follows the workspace; at the next start it becomes `previous.json` and is offered. An export, `Clear`, `Discard` or the switch in Advanced deletes it. A `.pdfanvil` project file has the same content.
- Files are referred to by path, size and SHA-256. A missing or changed file is reported and never used silently.
- Never write passwords, search terms, recognized text, or text under a redaction box (placed items, form values, typed titles and properties that repeat it). When the text under a box cannot be read, all typed titles and properties are left out. Say what was left out.

### Window and system (`desktop.rs`)
- **File windows and questions:** `tauri-plugin-dialog` is built with `xdg-portal`, so Linux shows the desktop's own file window (KDE, GNOME…); give each one a `title`. Never ask questions with the plugin's `ask`/`message`: on Linux they need `zenity` and answer Cancel without it. Use `Question.tsx`.
- One instance; files from the file manager, the command line or the Dock take the same way as a drop. The window comes back where it was, moved onto a screen that exists.
- `report.rs` builds the error report: always English, no file names, passwords or document text, home folder as `~`. Nothing is sent.

### Language (`lib/i18n.ts`, `lib/de.ts`, `lib/messages.ts`)
- Every visible text goes through `t("English")`, `tn(n, "1 page", "{n} pages")` or, in constants, `msg("…")` and `t` where it is shown. `npm test` fails on a missing, unused or mismatched German text. New backend messages also go into `messages.ts`.
- German is short and neutral (`Datei auswählen`), never `du` or `Sie`. Stored settings and jobs do not depend on the language.

### Compare (`compare.rs`, `CompareView.tsx`)
- Puts two PDFs side by side, open ones or files chosen only for this, marks what differs and steps through it (`←` / `→`). It reads the files as saved and never changes them or the workspace; files opened for it are kept apart from the workspace and dropped on closing.
- Pages are paired first, by their words or, without text, by how they look, so an added or removed page does not mark the pages after it. Words are then compared as text; text that only moved, also on to the next page, is a note and not a difference. What is not text is compared as a rendered picture with some tolerance; scans are first laid exactly over each other (`register.rs`: shift, tilt up to 3°, size, then tile by tile), and their strokes are compared at 200 DPI, so that a 0 that became a 5 is found. What counts as a change is measured against how much the rest of the page differs; lone specks are dust. A scan next to a page with text is compared by looks only.
- Bookmarks and document properties are not compared, and the result says so.
- `Save as PDF` (`side_by_side.rs`) puts the listed page pairs on landscape sheets with their marks. Pages are placed as form objects, not as pictures; comments and form fields are flattened into them first. Only the shown pages get into the file, and no document properties.

## Repository & CI Standards
- Organize Rust modules cleanly under `src-tauri/src/`:
  - `pdf/` (`renderer.rs`, `assembler.rs`, `compressor.rs`, `redactor.rs`, `ocr.rs`, `metadata.rs`, `search.rs`, `numbering.rs`, `stamp.rs`, `overlay.rs`, `forms.rs`, `textfont.rs`, `compare.rs`, `register.rs`, `side_by_side.rs`, `outline.rs`, `covered.rs`)
  - `commands.rs` (Tauri IPC commands)
- Releases (`.github/workflows/release.yml`): pushing a tag `v<version>` that equals the version in `src-tauri/tauri.conf.json` and `src-tauri/Cargo.toml` builds exactly one file per system into a draft: `PDF-Smithy_<version>_aarch64.dmg`, `PDF-Smithy_<version>_x64-setup.exe` (NSIS, per user) and `PDF-Smithy_<version>_amd64.AppImage`. The publish job adds `SHA256SUMS.txt` and publishes only when every build succeeded. Smithy Hub finds the files by the ends of these names, so do not change them or add other kinds of installers. A manual run only builds and tests; it keeps nothing. The workflow fetches and bundles the `pdfium` library of each system, so the files work without anything else installed.
- Run `cargo test`, `npm test` and `npm run build` at every milestone to verify zero warnings and clean compilation.
- `update.rs` is the same file in all seven apps: it asks GitHub once per start for the newest release (setting `update_notice`) and only shows a button that opens the download page. Errors stay silent; nothing is downloaded. It is off by default here, because this app works offline.
- The accent color is the one of the icon (`assets/icon.svg`). Every app has its own color; the icon style is shared.
- The app was called `pdf-anvil` before 1.0. That name stays inside: package and program name, identifier, settings folder, stored keys and the id in `forge-suite`. Changing any of them loses people's settings or breaks "Send to" and Smithy Hub.
- `NEWS.md` says what is new in the next version, in English under "New" and in German under "Neu", one short line each, for people who are not technical. It becomes the start of the release notes, and Smithy Hub shows it before an update, up to the "end of news" line. Empty both lists after a release.
