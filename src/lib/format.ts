// Number formatting for the monospace tabular readouts.
import { language } from "./i18n";

/** A number as it is written in the user's language. */
export const formatNumber = (n: number, digits = 0) => n.toLocaleString(language(), { minimumFractionDigits: digits, maximumFractionDigits: digits, useGrouping: false });

/** Sizes in steps of 1000, as limits for mail and uploads are meant. */
export function formatBytes(n: number): string {
  if (!Number.isFinite(n) || n <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB"];
  let i = 0;
  let v = n;
  while (v >= 1000 && i < units.length - 1) {
    v /= 1000;
    i++;
  }
  return `${formatNumber(v, v >= 100 || i === 0 ? 0 : 1)} ${units[i]}`;
}

export function formatDelta(input: number, output: number): string {
  if (!input) return "—";
  const pct = ((output - input) / input) * 100;
  return `${pct > 0 ? "+" : ""}${formatNumber(pct, 1)}%`;
}

export const pad2 = (n: number, width = 2) => String(n).padStart(width, "0");

export function formatIndex(i: number, total: number): string {
  const w = Math.max(2, String(total).length);
  return `${pad2(i, w)} / ${pad2(total, w)}`;
}

/** `210×297 mm` from points. */
export function formatMm(wPt: number, hPt: number): string {
  const mm = (pt: number) => Math.round((pt / 72) * 25.4);
  return `${mm(wPt)}×${mm(hPt)} mm`;
}

export const SOURCE_COLORS = ["#38BDF8", "#A78BFA", "#2DD4BF", "#34D399", "#FBBF24", "#FB923C", "#60A5FA", "#E879F9"];

export const sourceColor = (i: number) => SOURCE_COLORS[i % SOURCE_COLORS.length];

export const basename = (p: string) => p.split(/[\\/]/).pop() ?? p;

const PICTURES = ["jpg", "jpeg", "png"];
/** Word, Excel and PowerPoint files, as in `office.rs`. */
const OFFICE = ["doc", "docx", "odt", "rtf", "xls", "xlsx", "ods", "ppt", "pptx", "odp"];
const extension = (p: string) => basename(p).split(".").pop()?.toLowerCase() ?? "";

export const isOffice = (p: string) => OFFICE.includes(extension(p));
/** Files that become pages: PDFs, photos and scans, Word, Excel and PowerPoint files. */
export const isOpenable = (p: string) => extension(p) === "pdf" || PICTURES.includes(extension(p)) || isOffice(p);
/** The same with capital letters, for file dialogs that care. */
export const OPENABLE = ["pdf", ...PICTURES, ...OFFICE].flatMap((e) => [e, e.toUpperCase()]);
