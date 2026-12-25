// Typed page selections: `1-3, 7, 10-` (positions in the current page order, 1-based).

import { t, tn } from "./i18n";

export type PageRanges = { indexes: number[]; error?: undefined } | { indexes?: undefined; error: string };

/** Parses comma or space separated numbers and ranges; `5-` runs to the end, `-5` from the start. */
export function parsePageRanges(text: string, total: number): PageRanges {
  const parts = text
    .replace(/[‐-―−]/g, "-")
    .replace(/\s*-\s*/g, "-")
    .split(/[\s,;]+/)
    .filter(Boolean);
  if (!parts.length) return { error: t("Type page numbers, e.g. 1-3, 7, 10-") };
  const picked = new Set<number>();
  for (const part of parts) {
    const m = /^(\d*)(-?)(\d*)$/.exec(part);
    if (!m || (!m[1] && !m[3])) return { error: t("“{part}” is not a page or range", { part }) };
    const a = m[1] ? Number(m[1]) : 1;
    const b = m[3] ? Number(m[3]) : m[2] ? total : a;
    const [lo, hi] = m[1] && m[3] && a > b ? [b, a] : [a, b];
    if (lo < 1 || lo > total || hi > total) return { error: tn(total, "There is only 1 page", "There are only pages 1 to {n}") };
    for (let n = lo; n <= hi; n++) picked.add(n - 1);
  }
  return { indexes: [...picked].sort((x, y) => x - y) };
}
