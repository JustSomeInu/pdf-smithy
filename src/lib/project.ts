// The workspace as it is noted for a restart or saved as a project, and back. What must not
// reach the disk is left out here or, where the files have to be read for it, in project.rs.
import type { FieldValues, Highlight, Margins, Placed, PictureLayout, Redaction, SignatureImage, SourceInfo } from "./api";
import type { WorkBookmark } from "./bookmarks";
import { msg } from "./i18n";
import { savedStamp } from "./stamp";
import { COMPRESSION_PRESETS, defaultSettings, newId, thumbKey, type Settings, type State, type WorkPage } from "./store";

type WithoutId<T> = T extends unknown ? Omit<T, "id"> : never;

export interface ProjectPage {
  file: number;
  pageIndex: number;
  rotation: number;
  redactions: Redaction[];
  highlights: Highlight[];
  placed: WithoutId<Placed>[];
  crop: Margins | null;
}

export interface ProjectMark {
  level: number;
  /** Only titles the user has typed. */
  title: string | null;
  /** The bookmark of a file it was taken from: file and place. */
  from: [number, number] | null;
  heading: number | null;
  page: number | null;
  y: number | null;
  open: boolean;
}

interface Common {
  pages: ProjectPage[];
  bookmarks: ProjectMark[];
  settings: Record<string, unknown>;
  outputPath: string;
  images: Record<string, SignatureImage>;
  leftOut: string[];
}

export interface SaveJob extends Common {
  files: { sourceId: string; fields: FieldValues }[];
}

export interface Project extends Common {
  savedAt: number;
  files: { name: string; path: string; layout: PictureLayout | null; fields: FieldValues }[];
}

/** What was left out, as told to the user. */
export const LEFT_OUT: Record<string, string> = {
  signatures: msg("Signatures that are not remembered on this computer were not kept. Place them again."),
  ocr: msg("Recognized text was not kept. Run OCR again."),
  coveredText: msg("Text under redaction boxes was not kept."),
  typedText: msg("Bookmark titles, document properties or stamps that may repeat redacted text were not kept."),
};

/** Whether losing the workspace would lose work: more than one file just opened. */
export const worthKeeping = (s: State) => s.pages.length > 0 && (s.sourceOrder.length > 1 || s.past.length > 1);

export function toProject(state: State): SaveJob {
  const ids = [...new Set(state.pages.map((p) => p.sourceId))];
  const file = new Map(ids.map((id, i) => [id, i]));
  const place = new Map(state.pages.map((p, i) => [p.id, i]));
  const remembered = new Set(state.signatures.filter((s) => s.saved).map((s) => state.images[s.imageId].url));
  const leftOut = new Set<string>();
  const pages = state.pages.map((p): ProjectPage => {
    const placed = p.placed.filter((o) => o.kind !== "image" || remembered.has(state.images[o.imageId]?.url));
    if (placed.length < p.placed.length) leftOut.add("signatures");
    if (state.ocr[thumbKey(p.sourceId, p.pageIndex)]?.inject) leftOut.add("ocr");
    return {
      file: file.get(p.sourceId)!,
      pageIndex: p.pageIndex,
      rotation: p.rotation,
      redactions: p.redactions,
      highlights: p.highlights,
      placed: placed.map(({ id: _, ...o }) => o),
      crop: p.crop,
    };
  });
  const bookmarks = state.bookmarks.map((b): ProjectMark => {
    const from = b.from && file.has(b.from.file) ? ([file.get(b.from.file)!, b.from.index] as [number, number]) : null;
    const original = from && b.title === state.sources[b.from!.file].bookmarks[b.from!.index]?.title;
    return {
      level: b.level,
      title: original || (b.file && !b.named) ? null : b.title,
      from,
      heading: b.file ? (file.get(b.file) ?? null) : null,
      page: b.pageId ? (place.get(b.pageId) ?? null) : null,
      y: b.y,
      open: b.open,
    };
  });
  const used = new Set(pages.flatMap((p) => p.placed.flatMap((o) => (o.kind === "image" ? [o.imageId] : []))));
  const { password: _, ...settings } = state.settings;
  return {
    files: ids.map((sourceId) => ({ sourceId, fields: state.pages.find((p) => p.sourceId === sourceId)!.fields })),
    pages,
    bookmarks,
    settings,
    outputPath: state.outputPath,
    images: Object.fromEntries([...used].map((id) => [id, state.images[id]])),
    leftOut: [...leftOut],
  };
}

export interface Restored {
  sources: SourceInfo[];
  pages: WorkPage[];
  bookmarks: WorkBookmark[];
  settings: Partial<Settings>;
  images: Record<string, SignatureImage>;
}

/** Rebuilds the work from a project and its opened files; pages of missing ones are left out. */
export function fromProject(project: Project, opened: (SourceInfo | null)[]): Restored {
  const imageIds = new Map(Object.keys(project.images).map((id) => [id, newId()]));
  const pageIds: (string | null)[] = [];
  const pages = project.pages.flatMap((p): WorkPage[] => {
    const source = opened[p.file];
    const there = source && p.pageIndex < source.pages.length;
    const id = there ? newId() : null;
    pageIds.push(id);
    if (!there || !id) return [];
    const placed = p.placed.flatMap((o): Placed[] => {
      if (o.kind !== "image") return [{ ...o, id: newId() } as Placed];
      const imageId = imageIds.get(o.imageId);
      return imageId ? [{ ...o, id: newId(), imageId } as Placed] : [];
    });
    return [{ id, sourceId: source.id, pageIndex: p.pageIndex, rotation: p.rotation, redactions: p.redactions, highlights: p.highlights, placed, fields: project.files[p.file].fields, crop: p.crop }];
  });
  const bookmarks = project.bookmarks.flatMap((b): WorkBookmark[] => {
    const origin = b.from && opened[b.from[0]];
    const file = b.heading === null ? undefined : opened[b.heading]?.id;
    const pageId = b.page === null ? null : pageIds[b.page];
    if ((b.heading !== null && !file) || (b.page !== null && !pageId)) return [];
    return [
      {
        id: newId(),
        level: b.level,
        title: b.title ?? (origin && origin.bookmarks[b.from![1]]?.title) ?? "",
        pageId,
        y: b.y,
        open: b.open,
        ...(file && { file, named: b.title !== null }),
        ...(origin && { from: { file: origin.id, index: b.from![1] } }),
      },
    ];
  });
  return {
    sources: opened.filter((s) => s !== null),
    pages,
    bookmarks,
    settings: knownSettings(project.settings),
    images: Object.fromEntries([...imageIds].map(([id, fresh]) => [fresh, project.images[id]])),
  };
}

const CHOICES: Partial<Record<keyof Settings, unknown[]>> = {
  outputMode: ["merge", "split", "extract"],
  compression: [...Object.keys(COMPRESSION_PRESETS), "custom"],
  ocrLanguage: ["english", "latin"],
  redactStyle: ["black", "pixelate", "blur"],
  highlightColor: ["yellow", "green", "pink", "blue"],
  inkColor: ["black", "blue"],
};

/** The settings of a project this version knows, if they are of the kind it expects. */
function knownSettings(saved: Record<string, unknown>): Partial<Settings> {
  const isObject = (v: unknown) => typeof v === "object" && v !== null && !Array.isArray(v);
  const fits = (key: keyof Settings, v: unknown) => {
    if (key === "password") return false;
    if (CHOICES[key]) return CHOICES[key].includes(v);
    if (key === "maxMb") return v === null || (typeof v === "number" && v > 0);
    if (key === "pageNumbers" || key === "metadataEdits") return v === null || isObject(v);
    if (key === "stamp") return v === null || savedStamp(v) !== null;
    if (key === "pictures") return isObject(v) && ["a4", "letter", "fit"].includes((v as PictureLayout).page) && typeof (v as PictureLayout).marginMm === "number";
    return typeof v === typeof defaultSettings[key];
  };
  return Object.fromEntries((Object.keys(defaultSettings) as (keyof Settings)[]).filter((k) => k in saved && fits(k, saved[k])).map((k) => [k, saved[k]]));
}

const KEEP_KEY = "pdf-anvil.keepUnfinished";
export const keepsUnfinished = () => localStorage.getItem(KEEP_KEY) !== "off";
export const storeKeepsUnfinished = (on: boolean) => (on ? localStorage.removeItem(KEEP_KEY) : localStorage.setItem(KEEP_KEY, "off"));
