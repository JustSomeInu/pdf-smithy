// Workspace state: sources, the ordered page list, selection, thumbnails and export settings.
import type { FieldValues, Highlight, HighlightColor, InkColor, Margins, MetadataFields, NormRect, OcrLanguage, OcrPageResult, OutputMode, PageNumbers, PasswordOptions, PictureLayout, Placed, Redaction, RedactStyle, SignatureImage, SourceInfo } from "./api";
import { addFiles, forPages, prune, type WorkBookmark } from "./bookmarks";
import { msg } from "./i18n";
import type { Restored } from "./project";
import type { StampSettings } from "./stamp";

export interface WorkPage {
  id: string;
  sourceId: string;
  pageIndex: number;
  /** Extra clockwise rotation from the workspace (0/90/180/270). */
  rotation: number;
  /** Redaction boxes in the displayed frame (includes `rotation`). */
  redactions: Redaction[];
  /** Highlighter strokes in the displayed frame. */
  highlights: Highlight[];
  /** Text, marks and signatures placed on the page, in the displayed frame. */
  placed: Placed[];
  /** Changed form field values. A form belongs to its file, so all pages of a source agree. */
  fields: FieldValues;
  crop: Margins | null;
}

export type CompressionPreset = "off" | "balanced" | "email" | "custom";
export type Mode = "simple" | "advanced";

export interface Settings {
  outputMode: OutputMode;
  compression: CompressionPreset;
  dpi: number;
  quality: number;
  grayscale: boolean;
  stripMetadata: boolean;
  autoOcr: boolean;
  ocrLanguage: OcrLanguage;
  /** Style for newly drawn redaction boxes. */
  redactStyle: RedactStyle;
  highlightColor: HighlightColor;
  stripAnnotations: boolean;
  cleanUnused: boolean;
  metadataEdits: MetadataFields | null;
  password: PasswordOptions | null;
  splitEvery: number;
  pageNumbers: PageNumbers | null;
  stamp: StampSettings | null;
  /** Colour and text size for newly placed items. */
  inkColor: InkColor;
  textSize: number;
  /** Export form fields as plain page content instead of keeping them fillable. */
  flattenForms: boolean;
  pictures: PictureLayout;
  /** Largest size of each exported file, or null for any. */
  maxMb: number | null;
}

export interface OcrEntry {
  result: OcrPageResult;
  inject: boolean;
}

/** A page list with its bookmarks to go back (or forward) to, and the edit that separates it from the current one. */
export interface HistoryEntry {
  label: string;
  pages: WorkPage[];
  bookmarks: WorkBookmark[];
}

export interface State {
  sources: Record<string, SourceInfo>;
  sourceOrder: string[];
  pages: WorkPage[];
  bookmarks: WorkBookmark[];
  selected: string[];
  anchor: string | null;
  activePage: string | null;
  thumbs: Record<string, string>;
  ocr: Record<string, OcrEntry>;
  mode: Mode;
  settings: Settings;
  outputPath: string;
  past: HistoryEntry[];
  future: HistoryEntry[];
  /** Merge key of the newest history entry, while more of the same edit may join it. */
  merge: string | null;
  /** Signature pictures by id; kept for the session, so undo can bring placed ones back. */
  images: Record<string, SignatureImage>;
  signatures: SignatureEntry[];
}

/** A signature offered for placing. `saved` ones are also stored on this computer. */
export interface SignatureEntry {
  imageId: string;
  saved: boolean;
}

export const COMPRESSION_PRESETS: Record<Exclude<CompressionPreset, "custom">, { dpi: number; quality: number; label: string; note: string }> = {
  off: { dpi: 300, quality: 90, label: msg("Off"), note: msg("pictures unchanged") },
  balanced: { dpi: 150, quality: 80, label: msg("Balanced"), note: msg("good for most") },
  email: { dpi: 110, quality: 65, label: msg("Small"), note: msg("for e-mail") },
};

export const SIZE_LIMITS = [10, 25, 50, 100];

export const QUICK_PRESETS = {
  email: msg("For e-mail (under 5 MB)"),
  scrub: msg("Merge and remove document details"),
  ocr: msg("Make scans searchable (OCR)"),
  split: msg("One file per page"),
  archive: msg("Archive without quality loss"),
} as const;
export type QuickPreset = keyof typeof QUICK_PRESETS;

export const defaultSettings: Settings = {
  outputMode: "merge",
  compression: "balanced",
  dpi: 150,
  quality: 80,
  grayscale: false,
  stripMetadata: true,
  autoOcr: false,
  ocrLanguage: "english",
  redactStyle: "black",
  highlightColor: "yellow",
  stripAnnotations: false,
  cleanUnused: true,
  metadataEdits: null,
  password: null,
  splitEvery: 1,
  pageNumbers: null,
  stamp: null,
  inkColor: "black",
  textSize: 11,
  flattenForms: false,
  pictures: { page: "a4", marginMm: 10 },
  maxMb: null,
};

export const thumbKey = (sourceId: string, pageIndex: number) => `${sourceId}:${pageIndex}`;

const MODE_KEY = "pdf-anvil.mode";
const OCR_LANGUAGE_KEY = "pdf-anvil.ocrLanguage";
const SIGNATURES_KEY = "pdf-anvil.signatures";
const PICTURES_KEY = "pdf-anvil.pictures";

function savedSignatures(): Pick<State, "images" | "signatures"> {
  let list: unknown = [];
  try {
    list = JSON.parse((typeof localStorage !== "undefined" && localStorage.getItem(SIGNATURES_KEY)) || "[]");
  } catch {
    // Unreadable entry: start without saved signatures.
  }
  const ok = (Array.isArray(list) ? list : []).filter((s): s is SignatureImage => typeof s?.url === "string" && s.url.startsWith("data:image/") && s.w > 0 && s.h > 0);
  const entries = ok.map((s, i) => [`saved${i}`, { url: s.url, w: s.w, h: s.h }] as const);
  return { images: Object.fromEntries(entries), signatures: entries.map(([imageId]) => ({ imageId, saved: true })) };
}

/** Stores exactly the signatures marked as saved. Throws when the browser storage refuses. */
export function storeSignatures(state: Pick<State, "images" | "signatures">): void {
  const list = state.signatures.filter((s) => s.saved).map((s) => state.images[s.imageId]);
  if (list.length) localStorage.setItem(SIGNATURES_KEY, JSON.stringify(list));
  else localStorage.removeItem(SIGNATURES_KEY);
}

export const OCR_LANGUAGES: { value: OcrLanguage; label: string; note: string; title: string; downloadMb: number }[] = [
  { value: "english", label: msg("English"), note: msg("a–z only"), title: msg("ocrs recognizer: English and other unaccented text"), downloadMb: 12 },
  {
    value: "latin",
    label: msg("Deutsch + Latin"),
    note: "ä ö ü ß é ñ",
    title: msg("PP-OCRv5 Latin recognizer: German, French, Spanish, Polish and other Latin-script languages"),
    downloadMb: 10,
  },
];

function savedOcrLanguage(): OcrLanguage {
  const v = typeof localStorage !== "undefined" ? localStorage.getItem(OCR_LANGUAGE_KEY) : null;
  return v === "latin" ? "latin" : "english";
}

function savedPictures(): PictureLayout {
  try {
    const v = JSON.parse((typeof localStorage !== "undefined" && localStorage.getItem(PICTURES_KEY)) || "null");
    if (["a4", "letter", "fit"].includes(v?.page) && v.marginMm >= 0 && v.marginMm <= 50) return { page: v.page, marginMm: v.marginMm };
  } catch {
    // Unreadable entry: start with the default.
  }
  return defaultSettings.pictures;
}

export function initialState(): State {
  const saved = typeof localStorage !== "undefined" ? localStorage.getItem(MODE_KEY) : null;
  return {
    sources: {},
    sourceOrder: [],
    pages: [],
    bookmarks: [],
    selected: [],
    anchor: null,
    activePage: null,
    thumbs: {},
    ocr: {},
    mode: saved === "advanced" ? "advanced" : "simple",
    settings: { ...defaultSettings, ocrLanguage: savedOcrLanguage(), pictures: savedPictures() },
    outputPath: "",
    past: [],
    future: [],
    merge: null,
    ...savedSignatures(),
  };
}

export type Action =
  | { type: "addSources"; sources: SourceInfo[] }
  | { type: "restore"; work: Restored }
  | { type: "replaceSources"; sources: SourceInfo[] }
  | { type: "clear" }
  | { type: "thumbs"; entries: [string, string][] }
  | { type: "move"; activeId: string; overId: string }
  | { type: "select"; id: string; shift?: boolean; toggle?: boolean }
  | { type: "selectAll" }
  | { type: "selectNone" }
  | { type: "selectIndexes"; indexes: number[] }
  | { type: "selectParity"; parity: "even" | "odd" }
  | { type: "rotate"; ids: string[]; delta: number }
  | { type: "duplicate"; ids: string[] }
  | { type: "insertBlank"; source: SourceInfo; at: number }
  | { type: "delete"; ids: string[] }
  | { type: "setActive"; id: string | null }
  | { type: "setMode"; mode: Mode }
  | { type: "settings"; patch: Partial<Settings> }
  | { type: "quickPreset"; preset: QuickPreset }
  | { type: "outputPath"; path: string }
  | { type: "addRedaction"; id: string; rect: NormRect; style: RedactStyle }
  | { type: "addRedactions"; boxes: { id: string; rect: NormRect }[]; style: RedactStyle }
  | { type: "setRedactionStyle"; id: string; index: number; style: RedactStyle }
  | { type: "removeRedaction"; id: string; index: number }
  | { type: "clearRedactions"; id: string }
  | { type: "addHighlight"; id: string; rect: NormRect; color: HighlightColor }
  | { type: "removeHighlight"; id: string; index: number }
  | { type: "clearHighlights"; id: string }
  | { type: "setCrop"; ids: string[]; crop: Margins | null }
  | { type: "addPlaced"; id: string; item: Placed }
  | { type: "updatePlaced"; id: string; item: Placed; merge?: string }
  | { type: "removePlaced"; id: string; itemId: string }
  | { type: "clearPlaced"; id: string }
  | { type: "setField"; sourceId: string; key: string; values: string[] | null; merge?: string }
  | { type: "resetFields"; sourceId: string }
  | { type: "bookmarks"; label: string; list: WorkBookmark[] }
  | { type: "signatures"; images?: Record<string, SignatureImage>; list: SignatureEntry[] }
  | { type: "ocr"; key: string; result: OcrPageResult }
  | { type: "ocrInject"; key: string; inject: boolean }
  | { type: "undo" }
  | { type: "redo" };

let counter = 0;
export const newId = () => `p${Date.now().toString(36)}${(counter++).toString(36)}`;

const newPage = (sourceId: string, pageIndex: number): WorkPage => ({ id: newId(), sourceId, pageIndex, rotation: 0, redactions: [], highlights: [], placed: [], fields: {}, crop: null });

/** Where an empty page goes and how big it is: after `afterId`, or at the end, as big as the page it follows will be. */
export function blankPlace(state: State, afterId: string | null): { at: number; width: number; height: number } {
  const i = state.pages.findIndex((p) => p.id === afterId);
  const at = i < 0 ? state.pages.length : i + 1;
  const page = state.pages[at - 1];
  const info = page && state.sources[page.sourceId]?.pages[page.pageIndex];
  if (!info) return { at, width: 595, height: 842 };
  const [w, h] = page.rotation % 180 ? [info.heightPt, info.widthPt] : [info.widthPt, info.heightPt];
  const c = page.crop ?? { top: 0, right: 0, bottom: 0, left: 0 };
  return { at, width: w * (1 - c.left - c.right), height: h * (1 - c.top - c.bottom) };
}

/** Rotates a normalized rect inside the unit square by a multiple of 90° clockwise. */
export function rotateRect(r: NormRect, delta: number): NormRect {
  let out = r;
  const steps = (((delta / 90) % 4) + 4) % 4;
  for (let i = 0; i < steps; i++) out = { x: 1 - (out.y + out.h), y: out.x, w: out.h, h: out.w };
  return out;
}

export function rotateMargins(m: Margins, delta: number): Margins {
  let out = m;
  const steps = (((delta / 90) % 4) + 4) % 4;
  for (let i = 0; i < steps; i++) out = { top: out.left, right: out.top, bottom: out.right, left: out.bottom };
  return out;
}

function moveIds(pages: WorkPage[], selected: string[], activeId: string, overId: string): WorkPage[] {
  const from = pages.findIndex((p) => p.id === activeId);
  const to = pages.findIndex((p) => p.id === overId);
  if (from < 0 || to < 0 || from === to) return pages;
  const group = selected.includes(activeId) && selected.length > 1 ? new Set(selected) : new Set([activeId]);
  if (group.has(overId)) return pages;
  const moving = pages.filter((p) => group.has(p.id));
  const rest = pages.filter((p) => !group.has(p.id));
  let at = rest.findIndex((p) => p.id === overId);
  if (from < to) at += 1;
  return [...rest.slice(0, at), ...moving, ...rest.slice(at)];
}

function setMany(pages: WorkPage[], ids: string[], f: (p: WorkPage) => WorkPage): WorkPage[] {
  const set = new Set(ids);
  return pages.map((p) => (set.has(p.id) ? f(p) : p));
}

const HISTORY_LIMIT = 100;

/** Edits of the page list and its bookmarks that can be undone, as named in the UI. */
const EDITS: Partial<Record<Action["type"], string>> = {
  addSources: msg("Add files"),
  restore: msg("Restore work"),
  move: msg("Move pages"),
  rotate: msg("Rotate"),
  duplicate: msg("Duplicate"),
  insertBlank: msg("Insert blank page"),
  delete: msg("Delete pages"),
  addRedaction: msg("Add redaction"),
  addRedactions: msg("Find & redact"),
  setRedactionStyle: msg("Change redaction style"),
  removeRedaction: msg("Remove redaction"),
  clearRedactions: msg("Clear redactions"),
  addHighlight: msg("Add highlight"),
  removeHighlight: msg("Remove highlight"),
  clearHighlights: msg("Clear highlights"),
  setCrop: msg("Crop margins"),
  addPlaced: msg("Place item"),
  updatePlaced: msg("Change item"),
  removePlaced: msg("Remove item"),
  clearPlaced: msg("Clear placed items"),
  setField: msg("Fill in form"),
  resetFields: msg("Reset form"),
};

/** Swaps in another page list, going to the first page it changes. */
function restore(state: State, { pages, bookmarks }: HistoryEntry): State {
  const current = new Set(state.pages);
  const ids = new Set(pages.map((p) => p.id));
  const changed = pages.find((p) => !current.has(p));
  const kept = state.activePage && ids.has(state.activePage) ? state.activePage : null;
  return {
    ...state,
    pages,
    bookmarks,
    selected: state.selected.filter((id) => ids.has(id)),
    anchor: state.anchor && ids.has(state.anchor) ? state.anchor : null,
    activePage: changed?.id ?? kept ?? pages[0]?.id ?? null,
  };
}

export function reducer(state: State, a: Action): State {
  if (a.type === "undo") {
    const entry = state.past[state.past.length - 1];
    if (!entry) return state;
    return { ...restore(state, entry), merge: null, past: state.past.slice(0, -1), future: [...state.future, { label: entry.label, pages: state.pages, bookmarks: state.bookmarks }] };
  }
  if (a.type === "redo") {
    const entry = state.future[state.future.length - 1];
    if (!entry) return state;
    return { ...restore(state, entry), merge: null, future: state.future.slice(0, -1), past: [...state.past, { label: entry.label, pages: state.pages, bookmarks: state.bookmarks }] };
  }
  const next = apply(state, a);
  const label = a.type === "bookmarks" ? a.label : EDITS[a.type];
  if (!label || (next.pages === state.pages && next.bookmarks === state.bookmarks)) return next;
  // Repeated small steps of one edit (nudging, a size field) undo together.
  const merge = ("merge" in a && a.merge) || null;
  if (merge && merge === state.merge) return { ...next, future: [] };
  return { ...next, merge, past: [...state.past.slice(1 - HISTORY_LIMIT), { label, pages: state.pages, bookmarks: state.bookmarks }], future: [] };
}

function apply(state: State, a: Exclude<Action, { type: "undo" | "redo" }>): State {
  switch (a.type) {
    case "addSources": {
      const sources = { ...state.sources };
      const added = a.sources.map((source) => {
        const pages = source.pages.map((p) => newPage(source.id, p.index));
        sources[source.id] = source;
        return { source, pages };
      });
      const pages = [...state.pages, ...added.flatMap((f) => f.pages)];
      return {
        ...state,
        sources,
        sourceOrder: [...state.sourceOrder, ...a.sources.map((s) => s.id)],
        pages,
        bookmarks: addFiles(state.bookmarks, state.pages, added, newId, new Set(Object.values(sources).flatMap((s) => (s.picture || s.blank ? [s.id] : [])))),
        activePage: state.activePage ?? pages[0]?.id ?? null,
      };
    }
    case "restore": {
      const { sources, pages, bookmarks, settings, images } = a.work;
      return {
        ...state,
        sources: { ...state.sources, ...Object.fromEntries(sources.map((s) => [s.id, s])) },
        sourceOrder: [...state.sourceOrder, ...sources.map((s) => s.id)],
        pages: [...state.pages, ...pages],
        bookmarks: [...state.bookmarks, ...prune(bookmarks, () => true)],
        // Work that is already open keeps its settings.
        settings: state.pages.length ? state.settings : { ...state.settings, ...settings },
        images: { ...state.images, ...images },
        signatures: [...state.signatures, ...Object.keys(images).filter((id) => !state.signatures.some((s) => state.images[s.imageId]?.url === images[id].url)).map((imageId) => ({ imageId, saved: false }))],
        activePage: state.activePage ?? pages[0]?.id ?? null,
      };
    }
    case "replaceSources":
      return { ...state, sources: { ...state.sources, ...Object.fromEntries(a.sources.map((s) => [s.id, s])) } };
    case "clear":
      return { ...initialState(), mode: state.mode, settings: state.settings, images: state.images, signatures: state.signatures };
    case "thumbs": {
      const thumbs = { ...state.thumbs };
      for (const [k, v] of a.entries) thumbs[k] = v;
      return { ...state, thumbs };
    }
    case "move":
      return { ...state, pages: moveIds(state.pages, state.selected, a.activeId, a.overId) };
    case "select": {
      if (a.shift && state.anchor) {
        const i = state.pages.findIndex((p) => p.id === state.anchor);
        const j = state.pages.findIndex((p) => p.id === a.id);
        const [lo, hi] = i < j ? [i, j] : [j, i];
        const range = state.pages.slice(lo, hi + 1).map((p) => p.id);
        const selected = a.toggle ? Array.from(new Set([...state.selected, ...range])) : range;
        return { ...state, selected, activePage: a.id };
      }
      if (a.toggle) {
        const has = state.selected.includes(a.id);
        return { ...state, selected: has ? state.selected.filter((x) => x !== a.id) : [...state.selected, a.id], anchor: a.id, activePage: a.id };
      }
      return { ...state, selected: [a.id], anchor: a.id, activePage: a.id };
    }
    case "selectAll":
      return { ...state, selected: state.pages.map((p) => p.id) };
    case "selectNone":
      return { ...state, selected: [], anchor: null };
    case "selectIndexes": {
      const selected = a.indexes.flatMap((i) => state.pages[i]?.id ?? []);
      return { ...state, selected, anchor: selected[0] ?? null };
    }
    case "selectParity":
      // Output positions are 1-based: "odd" = 1st, 3rd, 5th…
      return { ...state, selected: state.pages.filter((_, i) => (i % 2 === 0) === (a.parity === "odd")).map((p) => p.id) };
    case "rotate":
      return {
        ...state,
        pages: setMany(state.pages, a.ids, (p) => ({
          ...p,
          rotation: (((p.rotation + a.delta) % 360) + 360) % 360,
          redactions: p.redactions.map((r) => ({ ...r, ...rotateRect(r, a.delta) })),
          highlights: p.highlights.map((h) => ({ ...h, ...rotateRect(h, a.delta) })),
          placed: p.placed.map((o) => ({ ...o, ...rotateRect(o, a.delta), turn: (((o.turn + a.delta) % 360) + 360) % 360 })),
          crop: p.crop ? rotateMargins(p.crop, a.delta) : null,
        })),
      };
    case "duplicate": {
      const set = new Set(a.ids);
      const pages: WorkPage[] = [];
      for (const p of state.pages) {
        pages.push(p);
        if (set.has(p.id)) pages.push({ ...p, id: newId(), redactions: [...p.redactions], highlights: [...p.highlights], placed: [...p.placed] });
      }
      return { ...state, pages };
    }
    case "insertBlank": {
      const { source } = a;
      const known = source.id in state.sources;
      const page = newPage(source.id, 0);
      return {
        ...state,
        sources: known ? state.sources : { ...state.sources, [source.id]: source },
        sourceOrder: known ? state.sourceOrder : [...state.sourceOrder, source.id],
        pages: [...state.pages.slice(0, a.at), page, ...state.pages.slice(a.at)],
        selected: [page.id],
        anchor: page.id,
        activePage: page.id,
      };
    }
    case "delete": {
      const set = new Set(a.ids);
      const pages = state.pages.filter((p) => !set.has(p.id));
      const activeGone = state.activePage && set.has(state.activePage);
      return {
        ...state,
        pages,
        bookmarks: forPages(state.pages, state.bookmarks, pages),
        selected: state.selected.filter((id) => !set.has(id)),
        activePage: activeGone ? (pages[0]?.id ?? null) : state.activePage,
      };
    }
    case "setActive":
      return { ...state, activePage: a.id };
    case "setMode":
      localStorage.setItem(MODE_KEY, a.mode);
      return { ...state, mode: a.mode };
    case "settings": {
      const settings = { ...state.settings, ...a.patch };
      if (a.patch.ocrLanguage) localStorage.setItem(OCR_LANGUAGE_KEY, a.patch.ocrLanguage);
      if (a.patch.pictures) localStorage.setItem(PICTURES_KEY, JSON.stringify(a.patch.pictures));
      if (a.patch.compression && a.patch.compression !== "custom") {
        const p = COMPRESSION_PRESETS[a.patch.compression];
        settings.dpi = p.dpi;
        settings.quality = p.quality;
      }
      return { ...state, settings };
    }
    case "quickPreset": {
      const s = state.settings;
      const patch: Record<QuickPreset, Partial<Settings>> = {
        email: { outputMode: "merge", compression: "email", ...COMPRESSION_PRESETS.email, maxMb: 5, stripMetadata: true, cleanUnused: true },
        scrub: { outputMode: "merge", stripMetadata: true, metadataEdits: null, stripAnnotations: false },
        ocr: { autoOcr: true, compression: "off", ...COMPRESSION_PRESETS.off },
        split: { outputMode: "split", splitEvery: 1 },
        archive: { outputMode: "merge", compression: "off", ...COMPRESSION_PRESETS.off, grayscale: false, maxMb: null, stripMetadata: false, autoOcr: false, cleanUnused: true },
      };
      return { ...state, settings: { ...s, ...patch[a.preset] } };
    }
    case "outputPath":
      return { ...state, outputPath: a.path };
    case "addRedaction":
      return { ...state, pages: setMany(state.pages, [a.id], (p) => ({ ...p, redactions: [...p.redactions, { ...a.rect, style: a.style }] })) };
    case "addRedactions": {
      const covers = (r: NormRect, b: NormRect) => r.x <= b.x && r.y <= b.y && r.x + r.w >= b.x + b.w && r.y + r.h >= b.y + b.h;
      const pages = state.pages.map((p) => {
        const fresh = a.boxes.filter((b) => b.id === p.id && !p.redactions.some((r) => covers(r, b.rect)));
        return fresh.length ? { ...p, redactions: [...p.redactions, ...fresh.map((b) => ({ ...b.rect, style: a.style }))] } : p;
      });
      return pages.some((p, i) => p !== state.pages[i]) ? { ...state, pages } : state;
    }
    case "setRedactionStyle":
      return {
        ...state,
        pages: setMany(state.pages, [a.id], (p) => ({ ...p, redactions: p.redactions.map((r, i) => (i === a.index ? { ...r, style: a.style } : r)) })),
      };
    case "addHighlight":
      return { ...state, pages: setMany(state.pages, [a.id], (p) => ({ ...p, highlights: [...p.highlights, { ...a.rect, color: a.color }] })) };
    case "removeHighlight":
      return { ...state, pages: setMany(state.pages, [a.id], (p) => ({ ...p, highlights: p.highlights.filter((_, i) => i !== a.index) })) };
    case "clearHighlights":
      return { ...state, pages: setMany(state.pages, [a.id], (p) => ({ ...p, highlights: [] })) };
    case "removeRedaction":
      return { ...state, pages: setMany(state.pages, [a.id], (p) => ({ ...p, redactions: p.redactions.filter((_, i) => i !== a.index) })) };
    case "clearRedactions":
      return { ...state, pages: setMany(state.pages, [a.id], (p) => ({ ...p, redactions: [] })) };
    case "addPlaced":
      return { ...state, pages: setMany(state.pages, [a.id], (p) => ({ ...p, placed: [...p.placed, a.item] })) };
    case "updatePlaced":
      return { ...state, pages: setMany(state.pages, [a.id], (p) => ({ ...p, placed: p.placed.map((o) => (o.id === a.item.id ? a.item : o)) })) };
    case "removePlaced":
      return { ...state, pages: setMany(state.pages, [a.id], (p) => ({ ...p, placed: p.placed.filter((o) => o.id !== a.itemId) })) };
    case "clearPlaced":
      return { ...state, pages: setMany(state.pages, [a.id], (p) => ({ ...p, placed: [] })) };
    case "setField": {
      const fill = (old: FieldValues) => {
        const { [a.key]: _, ...rest } = old;
        return a.values ? { ...rest, [a.key]: a.values } : rest;
      };
      return { ...state, pages: state.pages.map((p) => (p.sourceId === a.sourceId ? { ...p, fields: fill(p.fields) } : p)) };
    }
    case "resetFields":
      return { ...state, pages: state.pages.map((p) => (p.sourceId === a.sourceId ? { ...p, fields: {} } : p)) };
    case "bookmarks":
      return { ...state, bookmarks: a.list };
    case "signatures":
      return { ...state, images: { ...state.images, ...a.images }, signatures: a.list };
    case "setCrop":
      return { ...state, pages: setMany(state.pages, a.ids, (p) => ({ ...p, crop: a.crop })) };
    case "ocr":
      return { ...state, ocr: { ...state.ocr, [a.key]: { result: a.result, inject: true } } };
    case "ocrInject": {
      const entry = state.ocr[a.key];
      return entry ? { ...state, ocr: { ...state.ocr, [a.key]: { ...entry, inject: a.inject } } } : state;
    }
  }
}

/** What an error report says about the work: numbers and switches, no names or texts. */
export function reportContext(state: State): Record<string, string> {
  const s = state.settings;
  const count = (n: (p: WorkPage) => number) => String(state.pages.reduce((sum, p) => sum + n(p), 0));
  return {
    Mode: state.mode,
    Files: `${state.sourceOrder.length} (${Object.values(state.sources).filter((f) => f.picture).length} pictures)`,
    Pages: String(state.pages.length),
    Output: s.outputMode,
    Compression: s.compression === "off" ? "off" : `${s.dpi} DPI, quality ${s.quality}${s.grayscale ? ", grayscale" : ""}`,
    "Size limit": s.maxMb ? `${s.maxMb} MB` : "none",
    Redactions: count((p) => p.redactions.length),
    "Placed items": count((p) => p.placed.length),
    Stamp: s.stamp ? `${s.stamp.kind}, ${s.stamp.position}` : "none",
    "Form fields filled in": count((p) => Object.keys(p.fields).length),
    OCR: `${s.autoOcr ? "automatic" : "off"}, ${s.ocrLanguage}, ${Object.keys(state.ocr).length} pages read`,
    "Password set": s.password?.user || s.password?.owner ? "yes" : "no",
  };
}

/** Pictures that can still move to another page size: nothing on them has a place yet, also not in what undo brings back. */
export function movablePictures(state: State): string[] {
  const all = [state.pages, ...state.past.map((h) => h.pages), ...state.future.map((h) => h.pages)].flat();
  const fixed = new Set(all.filter((p) => p.redactions.length || p.highlights.length || p.placed.length || p.crop).map((p) => p.sourceId));
  for (const key of Object.keys(state.ocr)) fixed.add(key.slice(0, key.lastIndexOf(":")));
  return Object.values(state.sources).flatMap((s) => (s.picture && !fixed.has(s.id) ? [s.id] : []));
}

export interface Summary {
  pages: number;
  inputBytes: number;
  metadataFiles: number;
  scanned: number;
  redactions: number;
}

export function summarize(state: State): Summary {
  const used = new Set(state.pages.map((p) => p.sourceId));
  let inputBytes = 0;
  let metadataFiles = 0;
  for (const id of used) {
    const s = state.sources[id];
    if (!s) continue;
    inputBytes += s.size;
    if (s.metadata.foundCount > 0) metadataFiles++;
  }
  const scanned = state.pages.filter((p) => !state.sources[p.sourceId]?.pages[p.pageIndex]?.hasText).length;
  const redactions = state.pages.reduce((n, p) => n + p.redactions.length, 0);
  return { pages: state.pages.length, inputBytes, metadataFiles, scanned, redactions };
}
