// What the comparison view steps through and says about a report.
import type { CompareReport, CompareRow, ComparisonSheet } from "./api";
import { msg, t, tn } from "./i18n";

export interface CompareStep {
  /** Index of the page row. */
  row: number;
  /** Index of the change on that row, null for the row itself (a page added, removed, moved or resized). */
  change: number | null;
}

/** Every difference in page order. */
export function compareSteps(rows: CompareRow[]): CompareStep[] {
  return rows.flatMap((r, row) => {
    const whole = r.kind === "added" || r.kind === "removed" || r.kind === "moved" || r.resized;
    return [...(whole ? [{ row, change: null }] : []), ...r.changes.map((_, change) => ({ row, change }))];
  });
}

const COUNTS: Partial<Record<CompareRow["kind"], string>> = { changed: msg("{n} changed"), added: msg("{n} added"), removed: msg("{n} removed"), moved: msg("{n} moved") };

export function summarizeReport(report: CompareReport): { title: string; note?: string } {
  if (report.sameFile) return { title: t("The files are identical"), note: t("They are the same byte for byte.") };
  const count = (kind: CompareRow["kind"]) => report.rows.filter((r) => r.kind === kind).length;
  const parts = (["changed", "added", "removed", "moved"] as const).flatMap((k) => (count(k) ? [t(COUNTS[k]!, { n: count(k) })] : []));
  const shifted = report.rows.filter((r) => r.kind === "same" && r.shifted).length;
  const elsewhere = shifted ? tn(shifted, "On one page the text is the same but sits elsewhere.", "On {n} pages the text is the same but sits elsewhere.") : undefined;
  if (parts.length) return { title: tn(report.rows.length, "{changes} of 1 page", "{changes} of {n} pages", { changes: parts.join(" · ") }), note: elsewhere };
  return {
    title: t("No differences found"),
    note: `${elsewhere ?? tn(report.rows.length, "Text and looks are the same on the page.", "Text and looks are the same on all {n} pages.")} ${t("Bookmarks and document properties are not compared.")}`,
  };
}

/** What is different about a page as a whole, if anything. */
export function describePage(row: CompareRow): string | undefined {
  if (row.kind === "added") return t("Page {n} is new", { n: row.b! + 1 });
  if (row.kind === "removed") return t("Page {n} is no longer there", { n: row.a! + 1 });
  if (row.kind === "moved") return t("Page {a} is now page {b}", { a: row.a! + 1, b: row.b! + 1 });
  if (row.resized) return t("The page has another size or rotation");
  return undefined;
}

export function describeUnchanged(row: CompareRow): string {
  return row.shifted ? t("Same text, but some of it sits elsewhere on the page") : t("No differences on this page");
}

/** The pages of a saved comparison, one sheet per row. */
export function comparisonSheets(rows: CompareRow[]): ComparisonSheet[] {
  return rows.map((row) => {
    const marks = (side: "a" | "b") => row.changes.flatMap((c) => c[side].map((rect) => ({ rect, visual: c.kind === "visual" })));
    const count = row.changes.length ? tn(row.changes.length, "1 difference", "{n} differences") : undefined;
    const note = [describePage(row), count].filter(Boolean).join(" · ") || describeUnchanged(row);
    return { a: row.a, b: row.b, marksA: marks("a"), marksB: marks("b"), note };
  });
}

/** The fixed words of a saved comparison. */
export const comparisonLabels = () => ({
  before: t("Before"),
  after: t("After"),
  missingA: t("This page is not in the first file"),
  missingB: t("This page is not in the second file"),
  removed: t("Removed or changed"),
  added: t("New or changed"),
  visual: t("Looks different"),
});

/** Next to the second file, named after it. */
export const comparisonPath = (after: string) => `${after.replace(/\.[^.\\/]+$/, "")}-${t("comparison")}.pdf`;
