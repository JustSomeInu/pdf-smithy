// Advanced mode: page rail · zoomable canvas (+ OCR drawer) · inspector sidebar.
import { useEffect, useRef, useState } from "react";
import { ChevronLeft, ChevronRight, Crop, Hand, Highlighter, PenLine, RotateCw, ScanText, SquareDashed } from "lucide-react";
import { api, errorCode, events, type EngineStatus, type FormField, type Margins } from "../../lib/api";
import { useWorkspace } from "../../lib/context";
import { formatBytes, formatIndex, formatMm } from "../../lib/format";
import { msg, t } from "../../lib/i18n";
import type { Armed } from "../../lib/placed";
import { rotateRect, thumbKey } from "../../lib/store";
import { BlankPageButton } from "../BlankPageButton";
import { EmptyState } from "../EmptyState";
import { Segmented, cx } from "../ui/controls";
import type { FillState } from "./FillLayer";
import { BookmarksPanel } from "./BookmarksPanel";
import { FillPanel } from "./FillPanel";
import { FindPanel, matchKey, type FindState } from "./FindPanel";
import { OcrDrawer } from "./OcrDrawer";
import { PagePicturesPanel } from "./PagePicturesPanel";
import { OpenProject, ProjectPanel } from "./ProjectPanel";
import { PageRail } from "./PageRail";
import { PageViewer, type Tool, type Zoom } from "./PageViewer";
import { StampPanel } from "./StampPanel";
import { CompressionPanel, CropPanel, HighlightPanel, MetadataPanel, OcrPanel, PageNumbersPanel, PicturesPanel, RedactionPanel, SecurityPanel, UpdatesPanel, WhenDonePanel } from "./Panels";

const ZERO: Margins = { top: 0, right: 0, bottom: 0, left: 0 };

export function AdvancedView({ engine, refreshEngine }: { engine: EngineStatus | null; refreshEngine: () => void }) {
  const { state, dispatch, fail } = useWorkspace();
  const [tool, setTool] = useState<Tool>("pan");
  const [zoom, setZoom] = useState<Zoom>("fit");
  const [preview, setPreview] = useState(false);
  const [cropDraft, setCropDraft] = useState<Margins>(ZERO);
  const [drawer, setDrawer] = useState(false);
  const [ocrRunning, setOcrRunning] = useState<string | null>(null);
  const [modelProgress, setModelProgress] = useState<string | null>(null);
  const stopOcr = useRef(false);
  const [found, setFound] = useState<FindState | null>(null);
  const [armed, setArmed] = useState<Armed | null>(null);
  const [selectedItem, setSelectedItem] = useState<string | null>(null);
  const [editItem, setEditItem] = useState<string | null>(null);
  const [forms, setForms] = useState<Record<string, FormField[]>>({});

  // New files, OCR text or form values: what was found no longer covers everything.
  const filledIn = JSON.stringify(state.pages.map((p) => p.fields));
  useEffect(() => setFound(null), [state.sourceOrder, state.ocr, filledIn]);

  useEffect(() => {
    const un = events.modelProgress((p) => {
      const pct = p.total ? ` ${Math.round((p.done / p.total) * 100)}%` : ` ${formatBytes(p.done)}`;
      setModelProgress(t("Downloading {name}", { name: p.model }) + pct);
    });
    return () => void un.then((f) => f());
  }, []);

  const index = state.pages.findIndex((p) => p.id === state.activePage);
  const page = index >= 0 ? state.pages[index] : state.pages[0];

  useEffect(() => {
    if (!state.activePage && state.pages[0]) dispatch({ type: "setActive", id: state.pages[0].id });
  }, [state.activePage, state.pages, dispatch]);

  useEffect(() => setCropDraft(page?.crop ?? ZERO), [page?.id, page?.crop]); // reset draft per page and after undo

  useEffect(() => setSelectedItem(null), [page?.id]);
  useEffect(() => {
    if (tool !== "fill") setArmed(null);
  }, [tool]);

  // The form of the current file, read when it is first needed.
  const formSource = page && state.sources[page.sourceId]?.metadata.hasForms ? page.sourceId : null;
  useEffect(() => {
    if (!formSource || forms[formSource]) return;
    let live = true;
    api
      .listFields(formSource)
      .then((f) => live && setForms((all) => ({ ...all, [formSource]: f })))
      .catch((e) => live && fail(e, { prefix: msg("The form could not be read") }));
    return () => {
      live = false;
    };
  }, [formSource]);

  // Keyboard: ←/→ to change page, R to redact, H to highlight, F to fill & sign, P to pan.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.target instanceof HTMLInputElement || e.target instanceof HTMLTextAreaElement || e.target instanceof HTMLSelectElement) return;
      const i = state.pages.findIndex((p) => p.id === state.activePage);
      if (e.key === "ArrowRight" && i < state.pages.length - 1) dispatch({ type: "setActive", id: state.pages[i + 1].id });
      else if (e.key === "ArrowLeft" && i > 0) dispatch({ type: "setActive", id: state.pages[i - 1].id });
      else if (e.key === "r") setTool("redact");
      else if (e.key === "h") setTool("highlight");
      else if (e.key === "f" && !e.ctrlKey && !e.metaKey) setTool("fill");
      else if (e.key === "p") setTool("pan");
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [state.pages, state.activePage, dispatch]);

  if (!page)
    return (
      <EmptyState>
        <OpenProject />
      </EmptyState>
    );
  const src = state.sources[page.sourceId];
  const info = src?.pages[page.pageIndex];

  const pageMatches = (found?.pages ?? [])
    .filter((f) => f.sourceId === page.sourceId && f.pageIndex === page.pageIndex)
    .flatMap((f) => f.matches.flatMap((m, i) => (found?.skipped.has(matchKey(f, i)) ? [] : m.rects)))
    .map((r) => rotateRect(r, page.rotation));

  const fill: FillState = {
    armed,
    setArmed: (a) => {
      setArmed(a);
      if (a) setSelectedItem(null);
      if (a) setTool("fill");
    },
    selected: selectedItem,
    setSelected: setSelectedItem,
    show: (id) => {
      setTool("fill");
      setSelectedItem(id);
    },
    edit: editItem,
    setEdit: setEditItem,
    fields: (formSource && forms[formSource]) || null,
  };

  const ensureModels = async () => {
    try {
      await api.downloadOcrModels(state.settings.ocrLanguage);
      refreshEngine();
      return true;
    } catch (e) {
      fail(e);
      return false;
    } finally {
      setModelProgress(null);
    }
  };

  const ocrPages = async (targets: typeof state.pages) => {
    stopOcr.current = false;
    const language = state.settings.ocrLanguage;
    if (!engine?.ocrModels[language] && !(await ensureModels())) return;
    const seen = new Set<string>();
    const unique = targets.filter((p) => {
      const k = thumbKey(p.sourceId, p.pageIndex);
      if (seen.has(k)) return false;
      seen.add(k);
      return true;
    });
    for (let i = 0; i < unique.length; i++) {
      if (stopOcr.current) break;
      const p = unique[i];
      setOcrRunning(t("Recognizing {n} / {total}…", { n: i + 1, total: unique.length }));
      try {
        const result = await api.ocrPage(p.sourceId, p.pageIndex, language);
        dispatch({ type: "ocr", key: thumbKey(p.sourceId, p.pageIndex), result });
      } catch (e) {
        fail(e);
        if (errorCode(e) === "ocr_models") break;
      }
    }
    setOcrRunning(null);
    setDrawer(true);
  };

  // Labels shorten, then disappear, as the canvas gets narrower.
  const toolBtn = (id: Tool, label: string, Icon: typeof Hand, short = label) => (
    <button
      type="button"
      onClick={() => setTool(id)}
      aria-pressed={tool === id}
      aria-label={label}
      title={label}
      className={cx(
        "inline-flex items-center gap-1.5 h-7 px-2 @min-[600px]:px-2.5 text-[11px] font-semibold rounded-xs border transition-colors whitespace-nowrap shrink-0",
        tool === id ? (id === "redact" ? "bg-err border-err text-bg" : id === "highlight" ? "bg-warn border-warn text-bg" : id === "fill" ? "bg-accent border-accent text-accent-ink" : "bg-text border-text text-bg") : "border-line-strong text-muted hover:text-text",
      )}
    >
      <Icon size={13} strokeWidth={1.5} />
      <span className="hidden @min-[1000px]:inline">{label}</span>
      <span className="hidden @min-[840px]:inline @min-[1000px]:hidden">{short}</span>
    </button>
  );

  return (
    <div className="h-full grid grid-cols-[150px_1fr_330px] min-h-0">
      <PageRail />
      <section className="@container flex flex-col min-w-0 min-h-0">
        <div className="flex items-center gap-1.5 @min-[600px]:gap-2 h-11 px-3 border-b border-line bg-bg">
          {toolBtn("pan", t("Pan / Inspect"), Hand, t("Pan"))}
          {toolBtn("redact", t("Redact Area"), SquareDashed, t("Redact"))}
          {toolBtn("highlight", t("Highlight"), Highlighter)}
          {toolBtn("fill", t("Fill & Sign"), PenLine)}
          {toolBtn("crop", t("Crop margins"), Crop, t("Crop"))}
          <span className="w-px h-5 bg-line mx-1 shrink-0" />
          <Segmented<Zoom>
            ariaLabel={t("Zoom")}
            size="sm"
            value={zoom}
            onChange={setZoom}
            options={[
              { value: "fit", label: t("Fit") },
              { value: "100", label: "100%" },
              { value: "200", label: "200%" },
            ]}
          />
          <button
            className="inline-flex items-center justify-center w-7 h-7 border border-line-strong rounded-xs text-muted hover:text-text"
            title={t("Rotate 90°")}
            onClick={() => dispatch({ type: "rotate", ids: [page.id], delta: 90 })}
          >
            <RotateCw size={13} strokeWidth={1.5} />
          </button>
          <BlankPageButton icon after={page.id} />
          <button
            className={cx("inline-flex items-center gap-1.5 h-7 px-2.5 text-[11px] font-semibold border rounded-xs", drawer ? "border-accent text-accent" : "border-line-strong text-muted hover:text-text")}
            aria-label={t("OCR text")}
            title={t("OCR text")}
            onClick={() => setDrawer((d) => !d)}
          >
            <ScanText size={13} strokeWidth={1.5} /> <span className="hidden @min-[600px]:inline">OCR</span>
          </button>
          <div className="ml-auto flex items-center gap-2 num text-[11px] text-muted min-w-0 whitespace-nowrap overflow-hidden">
            {info && (
              <span className="hidden @min-[1000px]:inline">
                {info.paper} · {formatMm(info.widthPt, info.heightPt)}
                {!info.hasText && <span className="text-warn"> · {t("SCANNED")}</span>}
              </span>
            )}
            <button className="text-muted hover:text-text disabled:opacity-50" disabled={index <= 0} onClick={() => dispatch({ type: "setActive", id: state.pages[index - 1].id })} aria-label={t("Previous page")}>
              <ChevronLeft size={16} strokeWidth={1.5} />
            </button>
            <span className="text-text hidden @min-[600px]:inline">{formatIndex(index + 1, state.pages.length)}</span>
            <button
              className="text-muted hover:text-text disabled:opacity-50"
              disabled={index >= state.pages.length - 1}
              onClick={() => dispatch({ type: "setActive", id: state.pages[index + 1].id })}
              aria-label={t("Next page")}
            >
              <ChevronRight size={16} strokeWidth={1.5} />
            </button>
          </div>
        </div>
        <div className="flex-1 min-h-0 flex">
          <div className="flex-1 min-w-0">
            <PageViewer page={page} tool={tool} zoom={zoom} previewRedactions={preview} cropDraft={cropDraft} showWords={drawer} matches={pageMatches} fill={fill} />
          </div>
          {drawer && <OcrDrawer page={page} onClose={() => setDrawer(false)} running={!!ocrRunning} onRun={() => ocrPages([page])} />}
        </div>
      </section>
      <aside className="border-l border-line bg-panel overflow-y-auto">
        <FillPanel page={page} fill={fill} open={tool === "fill"} />
        <FindPanel found={found} setFound={setFound} />
        <RedactionPanel page={page} preview={preview} setPreview={setPreview} />
        <HighlightPanel page={page} />
        <CropPanel page={page} draft={cropDraft} setDraft={(m) => (setCropDraft(m), setTool("crop"))} />
        <BookmarksPanel page={page} />
        <PageNumbersPanel />
        <StampPanel />
        <PicturesPanel />
        <PagePicturesPanel page={page} />
        <CompressionPanel />
        <OcrPanel
          page={page}
          modelsReady={!!engine?.ocrModels[state.settings.ocrLanguage]}
          modelProgress={modelProgress}
          running={ocrRunning}
          onDownload={ensureModels}
          onRunPage={() => ocrPages([page])}
          onRunScanned={() => ocrPages(state.pages.filter((p) => !state.sources[p.sourceId]?.pages[p.pageIndex]?.hasText))}
          onCancel={() => (stopOcr.current = true)}
          drawerOpen={drawer}
          setDrawerOpen={setDrawer}
        />
        <MetadataPanel page={page} />
        <SecurityPanel />
        <WhenDonePanel />
        <ProjectPanel />
        <UpdatesPanel />
      </aside>
    </div>
  );
}
