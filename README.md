# PDF Smithy

**Put PDFs together, shrink them and black things out, without uploading anything.** For macOS, Windows and Linux, in English and German.

![PDF Smithy](assets/screenshot.webp)

## What it does

- Merges, sorts, turns, splits and shrinks PDFs. Photos and scans (JPEG, PNG) become pages too.
- Turns Word, Excel and PowerPoint files into PDFs, with an office program that is on the computer (see below).
- Redacts for real: what is under a box is removed from the file, and the result is checked.
- Fits files under a size, such as 10 MB for a mail.
- Brings back unfinished work after the app was closed or crashed.
- Advanced: fill in forms and sign, find & redact, bookmarks, page numbers, text recognition,
  pages as pictures, passwords, projects, actions when an export has finished.
- Speaks English and German (at the top right).

## Download

Take the file for your system from the [latest release](https://github.com/JustSomeInu/pdf-smithy/releases/latest). Everything the app needs is included, except for Word, Excel and PowerPoint files (see below).

| System | File |
| --- | --- |
| macOS (Apple chip) | `PDF-Smithy_<version>_aarch64.dmg` |
| Windows (64-bit) | `PDF-Smithy_<version>_x64-setup.exe` |
| Linux (64-bit) | `PDF-Smithy_<version>_amd64.AppImage` |

[Smithy Hub](https://github.com/JustSomeInu/smithy-hub/releases/latest) installs and updates all Smithy apps in one place.

To check a download, put `SHA256SUMS.txt` from the same page next to it and run
`sha256sum -c --ignore-missing SHA256SUMS.txt` (macOS: `shasum -a 256 -c --ignore-missing SHA256SUMS.txt`).
On Windows, compare the result of `Get-FileHash <file>` in PowerShell with the list.

### First start

The apps are not signed with a paid certificate, so macOS and Windows warn once.

- **macOS:** open the app and close the warning. Then go to **System Settings → Privacy & Security**,
  scroll down to the note about PDF Smithy and choose **Open Anyway**.
- **Windows:** when SmartScreen appears, choose **More info**, then **Run anyway**.
- **Linux:** make the `.AppImage` executable (file properties, or `chmod +x`) and start it.

### Updating

Install the new version over the old one: run the new `-setup.exe`, replace the app in
Applications, or swap the `.AppImage`. Settings are kept.

## How to use it

1. Press **Add files** or drop PDFs and photos on the window. Every page appears as a small picture.
2. Drag pages into order. Select pages to turn, duplicate or delete them, or insert a **Blank page**.
3. At the bottom, choose the result: one PDF, one file per page, or only the selected pages.
4. Choose how much to compress, or a size the file has to stay under, for example for a mail.
5. Click the path under **Save as** to choose where it goes, then press **Export PDF**.

**Word, Excel and PowerPoint files** (`.docx`, `.doc`, `.odt`, `.rtf`, `.xlsx`, `.xls`, `.ods`, `.pptx`, `.ppt`, `.odp`) are added the same way. An office program on
the computer turns them into PDFs, so that they look as they should: [LibreOffice](https://www.libreoffice.org/download/) (free), on Windows also Microsoft
Office, on a Mac also Pages, Numbers and Keynote. Tables get the pages they would have when printed. The original file stays as it is. If fonts of the document are missing on the computer, lines can break differently.

**Redacting:** switch to **Advanced**, draw boxes over what nobody should see, and export. The text and
pictures under the boxes are removed from the file, not just covered.

**Stamp:** in **Advanced**, put a word such as DRAFT or a logo on all pages or some of them.

**Many files:** on the start page, or with the button next to Compare in **Advanced**, the same steps (compression,
stamp, page numbers, removing details) run on several PDFs. Each is saved as a new file in a folder of your choice.

## Privacy

Files never leave the computer. The only download is the model for text recognition, once per language, when it is first used. If **Tell me about new versions** is turned on (it is off at first), the app asks GitHub once per start whether there is one.

## For developers

### Develop

```bash
npm install
scripts/fetch_pdfium.sh        # latest pdfium shared library -> src-tauri/resources/
npm run tauri dev
```

Without pdfium the app still merges, compresses and redacts; thumbnails, the page
viewer, OCR and comparing need it.

OCR models download once into the user cache directory on first use, per language:

- **English** — ocrs `text-detection.onnx` + `text-recognition.onnx` (~12 MB). Host override:
  `PDF_ANVIL_OCR_MODEL_BASE`.
- **Deutsch + Latin** — ocrs detection + PaddleOCR PP-OCRv5 Latin recognizer and its dictionary
  (~10 MB), pinned to one revision of
  [monkt/paddleocr-onnx](https://huggingface.co/monkt/paddleocr-onnx) and SHA-256-checked. Reads
  German (ä ö ü ß), French, Spanish, Polish and other Latin-script languages. Host override:
  `PDF_ANVIL_LATIN_MODEL_BASE`. Model license: see `THIRD_PARTY_NOTICES.md`.

### Verify

```bash
cargo test --manifest-path src-tauri/Cargo.toml
cargo test --release --manifest-path src-tauri/Cargo.toml -- --ignored ocr_reads   # OCR end to end (downloads models)
cargo test --manifest-path src-tauri/Cargo.toml -- --ignored office   # Word files (needs LibreOffice)
npm test                       # frontend logic and translations
npm run build
```

### Releases

Set the version in `src-tauri/tauri.conf.json` and `src-tauri/Cargo.toml`, commit, and push the tag `v<version>`.
`.github/workflows/release.yml` stops if the two do not match. It builds the three files into a draft,
adds `SHA256SUMS.txt` and publishes the release once every build has succeeded. Started by hand,
the workflow only builds and keeps the files for a few days, without a release.

The workflow downloads the latest pdfium for each system into `src-tauri/resources/`.

pdfium is looked up in Tauri's resource directory first, then next to the executable,
then in standard system library paths (`PDFIUM_DYNAMIC_LIB_PATH` overrides all of them).

### Layout

- `src-tauri/src/pdf/` — `renderer.rs` (pdfium thumbnails/inspection), `assembler.rs`
  (merge/reorder/rotate/crop/split), `metadata.rs` (Info/XMP), `compressor.rs` (image
  downsampling), `redactor.rs` (destructive redaction),
  `search.rs` (find & redact, post-redaction check), `compare.rs` (differences between two PDFs), `numbering.rs` (page numbers), `overlay.rs` (fill & sign),
  `forms.rs` (form fields: list, fill in, rebuild, flatten), `outline.rs` (bookmarks: read, prune, write),
  `covered.rs` (text under redaction boxes, held against bookmark titles),
  `textfont.rs` (embedded Inter from `src-tauri/fonts/`), `std_widths.rs` (standard font metrics), `ocr.rs` (ocrs detection, ocrs / PP-OCRv5 Latin recognition, `3 Tr` text layer)
- `src-tauri/src/office.rs` — Word, Excel and PowerPoint files through an office program
- `src-tauri/src/pdf/picture.rs` — photos as pages, pages as pictures
- `src-tauri/src/desktop.rs` (window, files opened from the file manager), `project.rs` (unfinished work, project files), `report.rs` (error report), `suite.rs` (parts shared with the sister apps)
- `src-tauri/src/commands.rs` — Tauri IPC commands and the export pipeline
- `src/` — React UI (`components/simple`, `components/advanced`, `lib/store.ts`); texts go through `lib/i18n.ts`, German is in `lib/de.ts`, backend messages in `lib/messages.ts`
- `tests/` — frontend tests

## License

Copyright © 2026 JustSomeInu. Free software under the [GNU General Public License](LICENSE), version 3 or
later. It comes without any warranty.

## Third-party parts

pdfium comes from [pdfium-binaries](https://github.com/bblanchon/pdfium-binaries). Fonts and text recognition models: see [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
