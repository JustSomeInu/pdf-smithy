// What the comparison view steps through and says about a report.
import type { CompareReport, CompareRow } from "./api";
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
