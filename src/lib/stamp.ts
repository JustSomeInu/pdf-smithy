// The stamp on exported pages: its settings and where it sits. The rules are the ones of the
// export (src-tauri/src/pdf/stamp.rs).
import type { SignatureImage, Stamp } from "./api";
import { msg } from "./i18n";
import { LINE_HEIGHT, measure, type PageSize } from "./placed";
import { parsePageRanges } from "./ranges";

export type StampPosition = "diagonal" | "center" | "topLeft" | "topRight" | "bottomLeft" | "bottomRight";
export type StampColor = "red" | "gray" | "blue" | "black";

export interface StampSettings {
  kind: "text" | "image";
  text: string;
  image: SignatureImage | null;
  position: StampPosition;
  /** Percent of the largest size that fits there. */
  size: number;
  opacity: number;
  color: StampColor;
  /** Pages like `1-3, 7` in the current order, or null for all. */
  pages: string | null;
}

export const STAMP_POSITIONS: [StampPosition, string][] = [
  ["diagonal", msg("Diagonal")],
  ["center", msg("Centre")],
  ["topLeft", msg("Top left")],
  ["topRight", msg("Top right")],
  ["bottomLeft", msg("Bottom left")],
  ["bottomRight", msg("Bottom right")],
];

export const STAMP_COLORS: Record<StampColor, { css: string; label: string }> = {
  red: { css: "rgb(78.4% 11.8% 11.8%)", label: msg("Red") },
  gray: { css: "rgb(42% 44.7% 50.2%)", label: msg("Grey") },
  blue: { css: "rgb(10.2% 22% 62%)", label: msg("Blue") },
  black: { css: "#000", label: msg("Black") },
};

/** The word is what most stamps say, in the language of the app when it is first turned on. */
export const defaultStamp = (word: string): StampSettings => ({ kind: "text", text: word, image: null, position: "diagonal", size: 80, opacity: 25, color: "red", pages: null });

/** Whether there is anything to stamp. */
export const stampShows = (s: StampSettings | null): s is StampSettings => !!s && (s.kind === "image" ? !!s.image : !!s.text.trim());

/** Places of the pages it goes on, among `total`. Pages that are gone are left out. */
export function stampedPages(s: StampSettings, total: number): number[] {
  const all = Array.from({ length: total }, (_, i) => i);
  if (s.pages === null) return all;
  const chosen = new Set(parsePageRanges(s.pages, 99999).indexes);
  return all.filter((i) => chosen.has(i));
}

/** For the export. `places` are the exported pages' places in the workspace; without them the page numbers count in each file. */
export function stampJob(s: StampSettings | null, places: number[]): Stamp | null {
  if (!stampShows(s)) return null;
  const on = new Set(stampedPages(s, Math.max(0, ...places.map((p) => p + 1))));
  return {
    text: s.kind === "text" ? s.text.trim() : "",
    image: s.kind === "image" ? s.image!.url : null,
    position: s.position,
    size: s.size / 100,
    opacity: s.opacity / 100,
    color: s.color,
    pages: s.pages === null ? null : places.flatMap((p, i) => (on.has(p) ? [i] : [])),
  };
}

/** Width divided by height. */
export const stampAspect = (s: StampSettings) => (s.kind === "image" ? s.image!.w / s.image!.h : measure(s.text.trim()) / LINE_HEIGHT);

/** Centre, size and clockwise turn in degrees, in points on the visible part of the page. */
export function stampPlace(page: PageSize, aspect: number, position: StampPosition, size: number): { x: number; y: number; w: number; h: number; turn: number } {
  const margin = Math.min(36, Math.min(page.w, page.h) * 0.06);
  const [roomW, roomH] = [page.w - 2 * margin, page.h - 2 * margin];
  const angle = position === "diagonal" ? Math.atan2(roomH, roomW) : 0;
  const [sin, cos] = [Math.sin(angle), Math.cos(angle)];
  const w = (size / 100) * Math.min(roomW / (cos + sin / aspect), roomH / (sin + cos / aspect));
  const h = w / aspect;
  const x = position.endsWith("Left") ? margin + w / 2 : position.endsWith("Right") ? page.w - margin - w / 2 : page.w / 2;
  const y = position.startsWith("top") ? margin + h / 2 : position.startsWith("bottom") ? page.h - margin - h / 2 : page.h / 2;
  return { x, y, w, h, turn: (-angle * 180) / Math.PI };
}

const isOneOf = (list: string[], v: unknown) => typeof v === "string" && list.includes(v);

/** The stamp of a saved project, if it is one. */
export function savedStamp(v: unknown): StampSettings | null {
  const s = v as StampSettings | null;
  const image = s?.image;
  const sound =
    typeof s === "object" &&
    s !== null &&
    isOneOf(["text", "image"], s.kind) &&
    typeof s.text === "string" &&
    (image === null || (typeof image?.url === "string" && image.url.startsWith("data:image/") && image.w > 0 && image.h > 0)) &&
    isOneOf(STAMP_POSITIONS.map(([p]) => p), s.position) &&
    s.size >= 5 &&
    s.size <= 100 &&
    s.opacity >= 5 &&
    s.opacity <= 100 &&
    isOneOf(Object.keys(STAMP_COLORS), s.color) &&
    (s.pages === null || typeof s.pages === "string");
  return sound ? s : null;
}
