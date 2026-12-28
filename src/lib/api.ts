// Typed wrappers around the Tauri commands and events in src-tauri/src/commands.rs.
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { tm } from "./messages";
import type { Project, SaveJob } from "./project";
import type { StampColor, StampPosition } from "./stamp";

export interface PageInfo {
  index: number;
  widthPt: number;
  heightPt: number;
  rotation: number;
  hasText: boolean;
  paper: string;
}

export interface MetadataFields {
  title?: string | null;
  author?: string | null;
  subject?: string | null;
  keywords?: string | null;
  creator?: string | null;
  producer?: string | null;
  creationDate?: string | null;
  modDate?: string | null;
}

export interface MetadataReport {
  fields: MetadataFields;
  hasInfo: boolean;
  hasXmp: boolean;
  foundCount: number;
  wasEncrypted: boolean;
  hasForms: boolean;
}

export interface SourceInfo {
  id: string;
  name: string;
  path: string;
  size: number;
  color: number;
  pages: PageInfo[];
  metadata: MetadataReport;
  bookmarks: Bookmark[];
  /** A photo or scan that became a page. */
  picture: boolean;
  /** An empty page made in the app, without a file. */
  blank?: boolean;
}

/** How photos and scans are put on their pages. */
export interface PictureLayout {
  page: "a4" | "letter" | "fit";
  marginMm: number;
}

export interface Bookmark {
  level: number;
  title: string;
  /** Page of the source file, or place in the job's pages. Null for a heading without a page. */
  page: number | null;
  /** Height on the displayed page (0 = top), null for the top. */
  y: number | null;
  open: boolean;
}

export interface NormRect {
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface Margins {
  top: number;
  right: number;
  bottom: number;
  left: number;
}

export interface OcrWord {
  text: string;
  rect: NormRect;
}

/** `english`: ocrs recognizer. `latin`: PP-OCRv5 Latin (German umlauts and ß, French, Spanish, …). */
export type OcrLanguage = "english" | "latin";

export interface OcrPageResult {
  text: string;
  words: OcrWord[];
  language: OcrLanguage;
}

export interface EngineStatus {
  pdfium: boolean;
  pdfiumError: string | null;
  ocrModels: Record<OcrLanguage, boolean>;
  modelsDir: string;
}

export interface OpenResult {
  sources: SourceInfo[];
  failed: { path: string; message: string; code?: string | null }[];
}

export type OutputMode = "merge" | "split" | "extract";

/** How a redaction box is covered after its content is removed. */
export type RedactStyle = "black" | "pixelate" | "blur";
export interface Redaction extends NormRect {
  style: RedactStyle;
}

export type HighlightColor = "yellow" | "green" | "pink" | "blue";
export interface Highlight extends NormRect {
  color: HighlightColor;
}

export type InkColor = "black" | "blue";
export type MarkShape = "check" | "cross" | "dot";

/** What a placed item shows. `imageId` refers to the job's `images`. */
export type PlacedContent =
  | { kind: "text"; text: string; sizePt: number; color: InkColor }
  | { kind: "mark"; shape: MarkShape; color: InkColor }
  | { kind: "image"; imageId: string };

/** Text, a mark or a signature on a page, in the displayed frame (includes the page's rotation). */
export type Placed = NormRect & {
  id: string;
  /** Clockwise turn of the item itself (0/90/180/270), from pages rotated after placing it. */
  turn: number;
} & PlacedContent;

export interface SignatureImage {
  url: string;
  w: number;
  h: number;
}

/** New form field values by field key: the text, the state that is on, or the chosen options. */
export type FieldValues = Record<string, string[]>;

export interface FormField {
  key: string;
  label: string;
  kind: "text" | "checkbox" | "radio" | "combo" | "list";
  /** What the PDF itself says. */
  values: string[];
  options: { value: string; label: string }[];
  multiline: boolean;
  editable: boolean;
  multiple: boolean;
  comb: boolean;
  maxLen: number | null;
  readOnly: boolean;
  /** Places on the source pages, in their displayed frame. `state` belongs to check boxes and radio buttons. */
  widgets: { pageIndex: number; rect: NormRect; turn: number; state: string | null; sizePt: number }[];
}

export interface PageSpec {
  sourceId: string;
  pageIndex: number;
  rotation: number;
  redactions: Redaction[];
  highlights: Highlight[];
  crop: Margins | null;
  ocrWords: OcrWord[] | null;
  overlays: Placed[];
}

export type SearchKind = "text" | "email" | "iban" | "card";
export interface SearchQuery {
  kind: SearchKind;
  text: string;
  matchCase: boolean;
  wholeWord: boolean;
}

export interface TextMatch {
  before: string;
  text: string;
  after: string;
  /** One box per line, in the source page's displayed frame. */
  rects: NormRect[];
}

export interface FoundPage {
  sourceId: string;
  pageIndex: number;
  /** False when the page has no readable text and no OCR result. */
  searchable: boolean;
  matches: TextMatch[];
}

export interface CompareChange {
  kind: "text" | "visual";
  before: string;
  after: string;
  /** Places on the page of the first and of the second file, in the displayed frame. */
  a: NormRect[];
  b: NormRect[];
}

export interface CompareRow {
  kind: "same" | "changed" | "added" | "removed" | "moved";
  a: number | null;
  b: number | null;
  changes: CompareChange[];
  resized: boolean;
  shifted: boolean;
}

export interface CompareReport {
  rows: CompareRow[];
  sameFile: boolean;
}

/** Two pages next to each other in a saved comparison. */
export interface ComparisonSheet {
  a: number | null;
  b: number | null;
  marksA: { rect: NormRect; visual: boolean }[];
  marksB: { rect: NormRect; visual: boolean }[];
  note: string;
}

export interface CompressOptions {
  maxDpi: number;
  jpegQuality: number;
  grayscale: boolean;
}

export interface PasswordOptions {
  user: string;
  owner: string;
  allowPrint: boolean;
  allowCopy: boolean;
}

export type NumberPosition = "topLeft" | "topCenter" | "topRight" | "bottomLeft" | "bottomCenter" | "bottomRight";
export interface PageNumbers {
  position: NumberPosition;
  start: number;
  showTotal: boolean;
  skipFirst: boolean;
}

/** See `StampSettings`. Shares instead of percent. */
export interface Stamp {
  text: string;
  /** Data URL of a logo, used instead of the text. */
  image: string | null;
  position: StampPosition;
  size: number;
  opacity: number;
  color: StampColor;
  /** Places in the output, or null for all pages. */
  pages: number[] | null;
}

export interface ExportJob {
  pages: PageSpec[];
  outputMode: OutputMode;
  /** Pages per file in split mode. */
  splitEvery: number;
  outputPath: string;
  overwrite: boolean;
  compression: CompressOptions | null;
  /** Largest size of each file. */
  maxBytes: number | null;
  stripMetadata: boolean;
  metadata: MetadataFields | null;
  autoOcr: boolean;
  ocrLanguage: OcrLanguage;
  stripAnnotations: boolean;
  cleanUnused: boolean;
  password: PasswordOptions | null;
  pageNumbers: PageNumbers | null;
  stamp: Stamp | null;
  /** Pictures used by the pages' overlays, as data URLs by id. */
  images: Record<string, string>;
  /** Changed form field values by source id. */
  fields: Record<string, FieldValues>;
  flattenForms: boolean;
  bookmarks: Bookmark[];
  /** Answer to the error code `bookmark_check`: titles could not be checked against a redaction. */
  uncheckedBookmarks: "keep" | "drop" | null;
}

export interface PictureOptions {
  folder: string;
  /** Places in the job's pages. */
  pages: number[];
  /** File name in front of the page number. */
  name: string;
  format: "png" | "jpeg";
  dpi: number;
  quality: number;
  grayscale: boolean;
}

/** The same steps for several files. */
export interface ManyOptions {
  folder: string;
  suffix: string;
  compression: CompressOptions | null;
  maxBytes: number | null;
  stripMetadata: boolean;
  pageNumbers: PageNumbers | null;
  stamp: Stamp | null;
}

export interface ManyResult {
  inputBytes: number;
  output: { path: string; bytes: number } | null;
  warnings: string[];
  /** Code `cancelled` for files that were not reached. */
  error: ApiError | null;
}

export interface ExportReport {
  outputs: { path: string; bytes: number }[];
  inputBytes: number;
  outputBytes: number;
  redaction: {
    glyphsRemoved: number;
    imagesBurned: number;
    imagesRemoved: number;
    pathsRemoved: number;
    annotationsRemoved: number;
    obscured: number;
  };
  compression: { imagesSeen: number; imagesRewritten: number; imagesDownsampled: number } | null;
  ocrPages: number;
  ocrWords: number;
  highlights: number;
  placed: number;
  warnings: string[];
}

/** Unfinished work that can be restored. */
export interface Offer {
  savedAt: number;
  pages: number;
  files: number;
}

export interface FileProblem {
  file: number;
  name: string;
  path: string;
  reason: "missing" | "changed" | "locked" | "unreadable" | "relaid" | "noOffice";
}

export interface OpenedProject {
  /** If there are any and the call did not go on without them, nothing was opened. */
  problems: FileProblem[];
  sources: (SourceInfo | null)[];
  project: Project | null;
}

/** Rejections from commands are `{ message, code? }`. */
export interface ApiError {
  message: string;
  code?: string;
}

export function errorMessage(e: unknown): string {
  if (e && typeof e === "object" && "message" in e) return String((e as ApiError).message);
  return String(e);
}

/** The same in the user's language, to be shown. */
export const shownError = (e: unknown) => tm(errorMessage(e));

export function errorCode(e: unknown): string | undefined {
  return e && typeof e === "object" && "code" in e ? (e as ApiError).code : undefined;
}

const thumbWidth = () => Math.round(200 * (window.devicePixelRatio || 1));

export const api = {
  newerVersion: () => invoke<string | null>("newer_version"),
  openDownloadPage: () => invoke<void>("open_download_page"),
  openOfficePage: () => invoke<void>("open_office_page"),
  engineStatus: () => invoke<EngineStatus>("engine_status"),
  openFiles: (paths: string[], layout: PictureLayout, password?: string) => invoke<OpenResult>("open_files", { paths, password: password ?? null, layout, thumbWidth: thumbWidth() }),
  relayoutPictures: (sourceIds: string[], layout: PictureLayout) => invoke<SourceInfo[]>("relayout_pictures", { sourceIds, layout, thumbWidth: thumbWidth() }),
  addBlankPage: (widthPt: number, heightPt: number) => invoke<SourceInfo>("add_blank_page", { widthPt, heightPt, thumbWidth: thumbWidth() }),
  cancelThumbnails: () => invoke<void>("cancel_thumbnails"),
  clearWorkspace: () => invoke<void>("clear_workspace"),
  closeSource: (id: string) => invoke<void>("close_source", { id }),
  renderPage: (sourceId: string, pageIndex: number, widthPx: number, rotation: number) =>
    invoke<string>("render_page", { sourceId, pageIndex, widthPx, rotation }),
  listFields: (sourceId: string) => invoke<FormField[]>("list_fields", { sourceId }),
  renderFilledPage: (sourceId: string, pageIndex: number, widthPx: number, rotation: number, values: FieldValues) =>
    invoke<string>("render_filled_page", { sourceId, pageIndex, widthPx, rotation, values }),
  suggestOutputPath: (sourcePath: string) => invoke<string>("suggest_output_path", { sourcePath }),
  downloadOcrModels: (language: OcrLanguage) => invoke<boolean>("download_ocr_models", { language }),
  ocrPage: (sourceId: string, pageIndex: number, language: OcrLanguage) =>
    invoke<OcrPageResult>("ocr_page", { sourceId, pageIndex, language }),
  findText: (targets: { sourceId: string; pageIndex: number; ocrWords: OcrWord[] | null }[], query: SearchQuery, fields: Record<string, FieldValues>) =>
    invoke<FoundPage[]>("find_text", { targets, query, fields }),
  importSignature: (path: string, clearBackground: boolean) => invoke<SignatureImage>("import_signature", { path, clearBackground }),
  unsupportedChars: (text: string) => invoke<string>("unsupported_chars", { text }),
  openCompared: (path: string, password?: string) => invoke<SourceInfo>("open_compared", { path, password: password ?? null }),
  comparePdfs: (before: string, after: string) => invoke<CompareReport>("compare_pdfs", { before, after }),
  cancelCompare: () => invoke<void>("cancel_compare"),
  closeCompared: () => invoke<void>("close_compared"),
  saveComparison: (before: string, after: string, sheets: ComparisonSheet[], labels: Record<string, string>, path: string, overwrite: boolean) =>
    invoke<void>("save_comparison", { before, after, sheets, labels, path, overwrite }),
  revealComparison: () => invoke<void>("reveal_comparison"),
  exportPdf: (job: ExportJob) => invoke<ExportReport>("export_pdf", { job }),
  exportPictures: (job: ExportJob, options: PictureOptions) => invoke<ExportReport>("export_pictures", { job, options }),
  exportMany: (paths: string[], options: ManyOptions) => invoke<ManyResult[]>("export_many", { paths, options }),
  pictureTargets: () => invoke<SendTarget[]>("picture_targets"),
  sendPictures: (target: string) => invoke<void>("send_pictures", { target }),
  cancelExport: () => invoke<void>("cancel_export"),
  takeOpened: () => invoke<string[]>("take_opened"),
  saveUnfinished: (job: SaveJob) => invoke<void>("save_unfinished", { job }),
  findUnfinished: () => invoke<Offer | null>("find_unfinished"),
  discardUnfinished: (current: boolean, previous: boolean) => invoke<void>("discard_unfinished", { current, previous }),
  saveProject: (path: string, job: SaveJob) => invoke<string[]>("save_project", { path, job }),
  openProject: (path: string | null, passwords: Record<number, string>, withoutProblems: boolean) =>
    invoke<OpenedProject>("open_project", { path, passwords, withoutProblems, thumbWidth: thumbWidth() }),
  revealOutput: () => invoke<void>("reveal_output"),
  sleepNow: () => invoke<void>("sleep_now"),
  errorReport: (error: string, files: string[], context: Record<string, string>) => invoke<string>("error_report", { error, files, context }),
  pathExists: (path: string) => invoke<boolean>("path_exists", { path }),
};

/** Another app that saved pictures can be sent to. */
export interface SendTarget {
  id: string;
  name: string;
}

export interface ThumbReady {
  sourceId: string;
  pageIndex: number;
  dataUrl: string;
}

export interface ExportProgress {
  stage: string;
  current: number;
  total: number;
}

export type CompareProgress = ExportProgress;

export interface ModelProgress {
  model: string;
  done: number;
  total: number | null;
}

export const events = {
  opened: (cb: () => void): Promise<UnlistenFn> => listen("app://opened", () => cb()),
  thumbReady: (cb: (t: ThumbReady) => void): Promise<UnlistenFn> => listen<ThumbReady>("pdf://thumb-ready", (e) => cb(e.payload)),
  thumbsDone: (cb: (ids: string[]) => void): Promise<UnlistenFn> => listen<string[]>("pdf://thumbs-done", (e) => cb(e.payload)),
  /** Without a result, the file has just been started. */
  manyProgress: (cb: (p: { file: number; result: ManyResult | null }) => void): Promise<UnlistenFn> =>
    listen<{ file: number; result: ManyResult | null }>("pdf://many-progress", (e) => cb(e.payload)),
  exportProgress: (cb: (p: ExportProgress) => void): Promise<UnlistenFn> =>
    listen<ExportProgress>("pdf://export-progress", (e) => cb(e.payload)),
  compareProgress: (cb: (p: CompareProgress) => void): Promise<UnlistenFn> =>
    listen<CompareProgress>("pdf://compare-progress", (e) => cb(e.payload)),
  modelProgress: (cb: (p: ModelProgress) => void): Promise<UnlistenFn> => listen<ModelProgress>("pdf://ocr-model", (e) => cb(e.payload)),
};
