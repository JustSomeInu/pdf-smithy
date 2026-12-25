// Geometry and text metrics of placed items. Text follows the same rules as the export
// (src-tauri/src/pdf/overlay.rs): Inter without kerning, 1.2 line height, top left origin.
import type { CSSProperties } from "react";
import type { InkColor, MarkShape, NormRect, Placed, SignatureImage } from "./api";
import { newId } from "./store";
import { language, msg, t } from "./i18n";

export interface PageSize {
  w: number;
  h: number;
}

export const LINE_HEIGHT = 1.2;
const ASCENT = 1984 / 2048;
const DESCENT = 494 / 2048;
/** First baseline below the top of the text, in multiples of the font size. */
export const FIRST_BASELINE = (LINE_HEIGHT + ASCENT - DESCENT) / 2;

export const MIN_TEXT = 4;
export const MAX_TEXT = 200;

export const INKS: Record<InkColor, string> = { black: "#000000", blue: "#1A389E" };

/** Plain advances only: the export places letters without kerning or contextual forms. */
export const TEXT_STYLE: CSSProperties = {
  fontFamily: "Inter",
  fontWeight: 400,
  fontKerning: "none",
  fontVariantLigatures: "none",
  fontFeatureSettings: '"calt" 0, "liga" 0, "kern" 0, "ccmp" 0',
  letterSpacing: 0,
  whiteSpace: "pre",
};

/** Loads every part of the text font, so measuring never falls back to another one. */
export function loadTextFont(): void {
  void document.fonts?.load("400 16px Inter", "aäłΩЖ€");
}

let ruler: HTMLSpanElement | null = null;

export function measure(line: string): number {
  if (!ruler) {
    ruler = document.createElement("span");
    Object.assign(ruler.style, TEXT_STYLE, { position: "absolute", left: "-9999px", top: "0", fontSize: "100px", visibility: "hidden" });
    ruler.setAttribute("aria-hidden", "true");
    document.body.append(ruler);
  }
  ruler.textContent = line;
  return ruler.getBoundingClientRect().width / 100;
}

const turned = (turn: number) => turn % 180 !== 0;

/** The item's own width and height in points, before its turn. */
export function uprightSize(o: Placed, page: PageSize): PageSize {
  const w = o.w * page.w;
  const h = o.h * page.h;
  return turned(o.turn) ? { w: h, h: w } : { w, h };
}

/** SVG transform from the item's own frame (points, top left origin) to the page's. */
export function placedTransform(o: Placed, page: PageSize): string {
  const [x, y, w, h] = [o.x * page.w, o.y * page.h, o.w * page.w, o.h * page.h];
  if (o.turn === 90) return `translate(${x + w} ${y}) rotate(90)`;
  if (o.turn === 180) return `translate(${x + w} ${y + h}) rotate(180)`;
  if (o.turn === 270) return `translate(${x} ${y + h}) rotate(270)`;
  return `translate(${x} ${y})`;
}

/** Gives the item another upright size, keeping its own top left corner where it is. */
function withSize<T extends Placed>(o: T, size: PageSize, page: PageSize): T {
  const w = (turned(o.turn) ? size.h : size.w) / page.w;
  const h = (turned(o.turn) ? size.w : size.h) / page.h;
  const x = o.turn === 90 || o.turn === 180 ? o.x + o.w - w : o.x;
  const y = o.turn === 180 || o.turn === 270 ? o.y + o.h - h : o.y;
  return { ...o, x, y, w, h };
}

export function cleanText(text: string): string {
  return text.normalize("NFC").replace(/\r\n?/g, "\n").replace(/\t/g, "    ").replace(/\s+$/, "");
}

/** Changes a text item's content or size and fits its box. */
export function setText(o: Placed & { kind: "text" }, patch: { text?: string; sizePt?: number }, page: PageSize): Placed {
  const next = { ...o, ...patch };
  const lines = next.text.split("\n");
  const w = Math.max(0.3, ...lines.map(measure)) * next.sizePt;
  return withSize(next, { w, h: lines.length * LINE_HEIGHT * next.sizePt }, page);
}

/** Keeps the item on the page (its top left corner, when it is larger than the page). */
export function clampToPage<T extends NormRect>(r: T): T {
  const fit = (at: number, size: number) => Math.max(0, Math.min(at, 1 - size));
  return { ...r, x: fit(r.x, r.w), y: fit(r.y, r.h) };
}

/** Scales an item from its displayed top left corner, keeping its proportions. */
export function scalePlaced(o: Placed, factor: number, page: PageSize): Placed {
  const longest = Math.max(o.w * page.w, o.h * page.h);
  const min = o.kind === "text" ? MIN_TEXT / o.sizePt : 5 / longest;
  const max = Math.min((1 - o.x) / o.w, (1 - o.y) / o.h, o.kind === "text" ? MAX_TEXT / o.sizePt : Infinity);
  let f = Math.max(min, Math.min(factor, max));
  if (o.kind !== "text") return { ...o, w: o.w * f, h: o.h * f };
  const sizePt = Math.max(MIN_TEXT, Math.round(o.sizePt * f * 2) / 2);
  f = sizePt / o.sizePt;
  return { ...o, sizePt, w: o.w * f, h: o.h * f };
}

/** An item type picked in the panel, waiting for a click on the page. */
export type Armed = { kind: "text" } | { kind: "date" } | { kind: "mark"; shape: MarkShape } | { kind: "image"; imageId: string };

export const today = () => new Date().toLocaleDateString(language(), { day: "2-digit", month: "2-digit", year: "numeric" });

/** The item a click at `at` (normalized) puts on the page, or null when its picture is gone. */
export function createPlaced(armed: Armed, at: { x: number; y: number }, page: PageSize, color: InkColor, sizePt: number, images: Record<string, SignatureImage>): Placed | null {
  const base = { id: newId(), x: at.x, y: at.y, w: 0, h: 0, turn: 0 };
  if (armed.kind === "text" || armed.kind === "date") {
    const o = setText({ ...base, kind: "text", text: armed.kind === "date" ? today() : "", sizePt, color }, {}, page);
    return clampToPage({ ...o, y: at.y - o.h / 2 });
  }
  let size: PageSize;
  if (armed.kind === "mark") size = { w: 11, h: 11 };
  else {
    const img = images[armed.imageId];
    if (!img) return null;
    const f = Math.min(160 / img.w, 56 / img.h, (page.w * 0.8) / img.w, (page.h * 0.8) / img.h);
    size = { w: img.w * f, h: img.h * f };
  }
  const rect = { w: size.w / page.w, h: size.h / page.h, x: at.x - size.w / page.w / 2, y: at.y - size.h / page.h / 2 };
  return clampToPage<Placed>(armed.kind === "mark" ? { ...base, ...rect, kind: "mark", shape: armed.shape, color } : { ...base, ...rect, kind: "image", imageId: armed.imageId });
}

export function placedLabel(o: Placed): string {
  if (o.kind === "text") return o.text.split("\n")[0] || t("Text");
  if (o.kind === "image") return t("Signature");
  return t({ check: msg("Check mark"), cross: msg("Cross"), dot: msg("Dot") }[o.shape]);
}
