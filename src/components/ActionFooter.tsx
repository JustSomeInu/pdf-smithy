// Export footer: Input → Output readout, output path, Export / Cancel and progress.
import { useEffect, useState } from "react";
import { save } from "@tauri-apps/plugin-dialog";
import { FolderOpen } from "lucide-react";
import { api, errorCode, events, shownError, type ExportJob, type ExportProgress, type ExportReport } from "../lib/api";
import { exported } from "../lib/bookmarks";
import { useWorkspace } from "../lib/context";
import { basename, formatBytes, formatDelta, pad2 } from "../lib/format";
import { summarize, thumbKey, type State, type WorkPage } from "../lib/store";
import { stampJob } from "../lib/stamp";
import { Button, cx } from "./ui/controls";
import { Question, type QuestionProps } from "./Question";
import { msg, t } from "../lib/i18n";
import { tm } from "../lib/messages";

const STAGES: Record<string, string> = {
  assemble: msg("Assembling pages"),
  redact: msg("Redacting"),
  "ocr-models": msg("Fetching OCR models"),
  ocr: msg("Running OCR"),
  compress: msg("Recompressing images"),
  fit: msg("Fitting under the size"),
  verify: msg("Checking redactions"),
  write: msg("Writing"),
  pictures: msg("Saving pictures"),
  done: msg("Done"),
};

const exportedPages = (state: State) => (state.settings.outputMode === "extract" ? state.pages.filter((p) => state.selected.includes(p.id)) : state.pages);

export function buildJob(state: State, overwrite: boolean, uncheckedBookmarks: ExportJob["uncheckedBookmarks"] = null, pages: WorkPage[] = exportedPages(state)): ExportJob {
  const s = state.settings;
  return {
    pages: pages.map((p) => {
      const ocr = state.ocr[thumbKey(p.sourceId, p.pageIndex)];
      return {
        sourceId: p.sourceId,
        pageIndex: p.pageIndex,
        rotation: p.rotation,
        redactions: p.redactions,
        highlights: p.highlights,
        crop: p.crop,
        ocrWords: ocr?.inject ? ocr.result.words : null,
        overlays: p.placed,
      };
    }),
    outputMode: s.outputMode,
    splitEvery: s.splitEvery,
    outputPath: state.outputPath,
    overwrite,
    compression: s.compression === "off" && !s.grayscale ? null : { maxDpi: s.dpi, jpegQuality: s.quality, grayscale: s.grayscale },
    maxBytes: s.maxMb ? Math.round(s.maxMb * 1_000_000) : null,
    stripMetadata: s.stripMetadata,
    metadata: s.metadataEdits,
    autoOcr: s.autoOcr,
    ocrLanguage: s.ocrLanguage,
    stripAnnotations: s.stripAnnotations,
    cleanUnused: s.cleanUnused,
    password: s.password && (s.password.user || s.password.owner) ? s.password : null,
    pageNumbers: s.pageNumbers,
    stamp: stampJob(s.stamp, pages.map((p) => state.pages.indexOf(p))),
    images: Object.fromEntries(pages.flatMap((p) => p.placed.flatMap((o) => (o.kind === "image" ? [[o.imageId, state.images[o.imageId].url]] : [])))),
    fields: Object.fromEntries(pages.map((p) => [p.sourceId, p.fields])),
    flattenForms: s.flattenForms,
    bookmarks: exported(state.pages, state.bookmarks, pages, state.sources, s.stripMetadata),
    uncheckedBookmarks,
  };
}

export function ActionFooter() {
  const { state, dispatch, toast, fail, finished, unfinished, busy, setBusy } = useWorkspace();
  const [progress, setProgress] = useState<ExportProgress | null>(null);
  const [report, setReport] = useState<ExportReport | null>(null);
  const [question, setQuestion] = useState<QuestionProps | null>(null);
  const ask = (text: string, yes: string, no: string) =>
    new Promise<boolean>((resolve) => {
      const onAnswer = (answer: boolean) => {
        setQuestion(null);
        resolve(answer);
      };
      setQuestion({ text, yes, no, onAnswer });
    });
  const sum = summarize(state);
  const s = state.settings;

  useEffect(() => {
    const un = events.exportProgress(setProgress);
    return () => void un.then((f) => f());
  }, []);
  useEffect(() => {
    if (!busy) setProgress(null);
  }, [busy]);

  // Results go stale as soon as anything that affects the output changes.
  useEffect(() => setReport(null), [state.pages, state.bookmarks, state.settings]);

  const extractEmpty = s.outputMode === "extract" && state.selected.length === 0;

  const choosePath = async () => {
    const path = await save({
      title: s.outputMode === "split" ? t("Base name for split files") : t("Export PDF"),
      defaultPath: state.outputPath || undefined,
      filters: [{ name: "PDF", extensions: ["pdf"] }],
    });
    if (path) dispatch({ type: "outputPath", path: path.toLowerCase().endsWith(".pdf") ? path : `${path}.pdf` });
  };

  const run = async (overwrite = false, unchecked: ExportJob["uncheckedBookmarks"] = null): Promise<void> => {
    if (!state.outputPath) {
      await choosePath();
      return;
    }
    setBusy(true);
    setReport(null);
    setProgress({ stage: "assemble", current: 0, total: 1 });
    const job = buildJob(state, overwrite, unchecked);
    try {
      const r = await api.exportPdf(job);
      setBusy(false);
      finished("done");
      unfinished.exported(state);
      setReport(r);
      const where = r.outputs.length === 1 ? basename(r.outputs[0].path) : t("{n} files", { n: r.outputs.length });
      toast("ok", t("Exported {where} · {before} → {after}", { where, before: formatBytes(r.inputBytes), after: formatBytes(r.outputBytes) }));
      for (const w of r.warnings) toast("info", tm(w));
      if (r.redaction.glyphsRemoved + r.redaction.imagesBurned + r.redaction.pathsRemoved > 0) {
        const { glyphsRemoved: glyphs, imagesBurned: images, pathsRemoved: paths, obscured } = r.redaction;
        const covered = obscured ? ` · ${t("{n} pixelated or blurred", { n: obscured })}` : "";
        toast("info", t("Removed by redaction · characters: {glyphs} · images: {images} · drawings: {paths}", { glyphs, images, paths }) + covered);
      }
    } catch (e) {
      const code = errorCode(e);
      if (code === "exists") {
        setBusy(false);
        setProgress(null);
        if (await ask(t("{problem}. Overwrite?", { problem: shownError(e) }), t("Overwrite"), t("Cancel"))) return run(true, unchecked);
        return;
      }
      if (code === "bookmark_check") {
        setBusy(false);
        setProgress(null);
        const shown = job.bookmarks.slice(0, 8).map((b) => `• ${b.title.length > 60 ? `${b.title.slice(0, 60)}…` : b.title}`);
        const more = job.bookmarks.length > 8 ? `\n${t("… and {n} more", { n: job.bookmarks.length - 8 })}` : "";
        const text = `${shownError(e)}.\n\n${shown.join("\n")}${more}\n\n${t("Keep the bookmarks only if none of them gives away what you redacted.")}`;
        const keep = await ask(text, t("Keep bookmarks"), t("Leave them out"));
        return run(overwrite, keep ? "keep" : "drop");
      }
      if (code !== "cancelled") fail(e);
      else toast("info", t("Export cancelled"));
      setBusy(false);
      finished(code === "cancelled" ? "cancelled" : "failed");
    } finally {
      setBusy(false);
      setProgress(null);
    }
  };

  const pct = progress && progress.total ? Math.min(100, (progress.current / progress.total) * 100) : 0;
  const delta = report ? formatDelta(report.inputBytes, report.outputBytes) : null;
  const saved = report ? report.outputBytes < report.inputBytes : false;

  return (
    <footer className="relative flex items-center gap-4 h-16 px-4 border-t border-line bg-bg">
      {question && <Question {...question} />}
      {busy && (
        <div className="absolute left-0 right-0 top-0 h-[2px] bg-raised overflow-hidden">
          <div className="h-full bg-accent transition-[width] duration-200" style={{ width: `${Math.max(4, pct)}%` }} />
        </div>
      )}
      <div className="flex flex-col min-w-[260px]">
        <span className="label">{t("Size")}</span>
        <span className="num text-[13px] whitespace-nowrap">
          <span className="text-text">{formatBytes(sum.inputBytes)}</span>
          <span className="text-dim"> → </span>
          <span className={report ? "text-text" : "text-dim"}>{report ? formatBytes(report.outputBytes) : "—"}</span>
          {delta && (
            <>
              <span className="text-dim"> | </span>
              <span className={saved ? "text-ok" : "text-warn"}>{delta}</span>
            </>
          )}
        </span>
      </div>

      <div className="flex-1 flex flex-col min-w-0">
        <span className="label">{s.outputMode === "split" ? t("Save as ({numbers})", { numbers: s.splitEvery === 1 ? "‑p01, ‑p02 …" : `‑p01‑${pad2(s.splitEvery)} …` }) : t("Save as")}</span>
        <button
          type="button"
          onClick={choosePath}
          disabled={busy}
          className="flex items-center gap-2 min-w-0 text-left num text-[12px] text-muted hover:text-text disabled:opacity-50"
          title={state.outputPath}
        >
          <FolderOpen size={14} strokeWidth={1.5} className="shrink-0" />
          <span className={cx("truncate", state.outputPath && "text-text")}>{state.outputPath || t("Choose where to save…")}</span>
        </button>
      </div>

      {busy && progress && (
        <span className="num text-[11px] text-accent uppercase tracking-[0.12em] whitespace-nowrap">
          {t(STAGES[progress.stage] ?? progress.stage)}
          {progress.total > 1 ? ` ${progress.current + 1}/${progress.total}` : ""}
        </span>
      )}
      {busy ? (
        <Button variant="danger" onClick={() => api.cancelExport()}>
          {t("Cancel")}
        </Button>
      ) : (
        <Button
          variant="primary"
          className="h-10 px-6"
          disabled={state.pages.length === 0 || extractEmpty}
          title={extractEmpty ? t("Select pages to extract") : undefined}
          onClick={() => run()}
        >
          {t("Export PDF")}
        </Button>
      )}
    </footer>
  );
}
