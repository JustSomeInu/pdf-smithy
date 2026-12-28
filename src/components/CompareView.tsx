// Compare two PDFs side by side and step through the differences. Works on the files as they
// are; the workspace stays as it is behind this view.
import { useCallback, useEffect, useMemo, useRef, useState, type FormEvent, type MutableRefObject } from "react";
import { open, save } from "@tauri-apps/plugin-dialog";
import { useVirtualizer } from "@tanstack/react-virtual";
import { ArrowLeftRight, ChevronLeft, ChevronRight, Download, FolderOpen, X } from "lucide-react";
import { api, errorCode, events, shownError, type CompareProgress, type CompareReport, type CompareRow, type NormRect, type SourceInfo } from "../lib/api";
import { comparisonLabels, comparisonPath, comparisonSheets, compareSteps, describePage, describeUnchanged, summarizeReport, type CompareStep } from "../lib/compare";
import { useWorkspace } from "../lib/context";
import { basename, formatBytes } from "../lib/format";
import { pct } from "./marks";
import { Button, Chip, IconButton, Segmented, cx } from "./ui/controls";
import { msg, t, tn } from "../lib/i18n";

type Slot = "a" | "b";
type Files = Record<Slot, SourceInfo | null>;

const NAMES: Record<Slot, string> = { a: msg("Before"), b: msg("After") };
const STAGES: Record<string, string> = { read: msg("Reading pages"), look: msg("Looking at pages"), compare: msg("Comparing pages") };

const TAGS: Record<CompareRow["kind"], { label: string; tone: string }> = {
  same: { label: msg("Same"), tone: "text-dim" },
  changed: { label: msg("Changed"), tone: "text-warn" },
  added: { label: msg("Added"), tone: "text-ok" },
  removed: { label: msg("Removed"), tone: "text-err" },
  moved: { label: msg("Moved"), tone: "text-muted" },
};

export function CompareView({ onClose, drop }: { onClose: () => void; drop: MutableRefObject<((paths: string[]) => void) | null> }) {
  const { state } = useWorkspace();
  const used = useMemo(() => state.sourceOrder.filter((id) => state.pages.some((p) => p.sourceId === id)).map((id) => state.sources[id]).filter((s) => !s.blank), [state.sourceOrder, state.pages, state.sources]);
  const [files, setFiles] = useState<Files>({ a: used[0] ?? null, b: used[1] ?? null });
  const [report, setReport] = useState<CompareReport | null>(null);
  const [progress, setProgress] = useState<CompareProgress | null>(null);
  const [running, setRunning] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const request = useRef(0);

  useEffect(() => {
    const un = events.compareProgress(setProgress);
    return () => {
      void un.then((f) => f());
      request.current++;
      void api.closeCompared();
    };
  }, []);

  const put = (slot: Slot, info: SourceInfo) => {
    setFiles((f) => ({ ...f, [slot]: info }));
    setError(null);
  };

  const run = async () => {
    if (!files.a || !files.b) return;
    const id = ++request.current;
    setRunning(true);
    setProgress(null);
    setError(null);
    try {
      const r = await api.comparePdfs(files.a.id, files.b.id);
      if (id === request.current) setReport(r);
    } catch (e) {
      if (id === request.current && errorCode(e) !== "cancelled") setError(shownError(e));
    } finally {
      if (id === request.current) setRunning(false);
    }
  };

  // The page behind keeps its own keys to itself.
  const onKey = useRef<((e: KeyboardEvent) => void) | null>(null);
  useEffect(() => {
    const listen = (e: KeyboardEvent) => {
      e.stopPropagation();
      if (e.key === "Escape") onClose();
      else if (!(e.target instanceof HTMLInputElement && e.target.type !== "checkbox") && !(e.target instanceof HTMLSelectElement)) onKey.current?.(e);
    };
    window.addEventListener("keydown", listen, true);
    return () => window.removeEventListener("keydown", listen, true);
  }, [onClose]);

  return (
    <div role="dialog" aria-modal="true" aria-label={t("Compare two PDFs")} className="fixed inset-0 z-30 flex flex-col bg-bg">
      <header className="flex items-center gap-3 h-14 px-4 border-b border-line shrink-0">
        <span className="label !text-text shrink-0">{t("Compare")}</span>
        {report && files.a && files.b && (
          <span className="flex items-center gap-2 num text-[12px] text-muted min-w-0">
            <span className="truncate text-text" title={files.a.path}>
              {files.a.name}
            </span>
            <span className="text-dim">→</span>
            <span className="truncate text-text" title={files.b.path}>
              {files.b.name}
            </span>
          </span>
        )}
        <div className="ml-auto flex items-center gap-2 shrink-0">
          {report && (
            <Button size="sm" onClick={() => setReport(null)}>
              {t("Other files")}
            </Button>
          )}
          <IconButton label={t("Close (Esc)")} onClick={onClose}>
            <X size={14} strokeWidth={1.5} />
          </IconButton>
        </div>
      </header>
      {report && files.a && files.b ? (
        <Result report={report} files={{ a: files.a, b: files.b }} onKey={onKey} />
      ) : (
        <Setup files={files} used={used} put={put} swap={() => setFiles((f) => ({ a: f.b, b: f.a }))} run={run} running={running} progress={progress} error={error} drop={drop} />
      )}
    </div>
  );
}

function Setup({
  files,
  used,
  put,
  swap,
  run,
  running,
  progress,
  error,
  drop,
}: {
  files: Files;
  used: SourceInfo[];
  put: (slot: Slot, info: SourceInfo) => void;
  swap: () => void;
  run: () => void;
  running: boolean;
  progress: CompareProgress | null;
  error: string | null;
  drop: MutableRefObject<((paths: string[]) => void) | null>;
}) {
  const { pdfium } = useWorkspace();
  const [problem, setProblem] = useState<Record<Slot, { message: string; locked?: string } | null>>({ a: null, b: null });
  const [opening, setOpening] = useState<Slot | null>(null);

  const load = useCallback(
    async (slot: Slot, path: string, password?: string) => {
      setOpening(slot);
      try {
        put(slot, await api.openCompared(path, password));
        setProblem((p) => ({ ...p, [slot]: null }));
      } catch (e) {
        const locked = errorCode(e) === "password";
        const message = locked && password ? t("This password does not open the file") : `${basename(path)}: ${shownError(e)}`;
        setProblem((p) => ({ ...p, [slot]: { message, locked: locked ? path : undefined } }));
      } finally {
        setOpening(null);
      }
    },
    [put],
  );

  useEffect(() => {
    drop.current = (paths) => {
      if (running) return;
      const pdfs = paths.filter((p) => p.toLowerCase().endsWith(".pdf"));
      if (pdfs.length > 1) void load("a", pdfs[0]).then(() => load("b", pdfs[1]));
      else if (pdfs.length) void load(files.a ? "b" : "a", pdfs[0]);
    };
    return () => {
      drop.current = null;
    };
  });

  const choose = async (slot: Slot) => {
    const path = await open({ title: t("{side}: choose a PDF", { side: t(NAMES[slot]) }), multiple: false, filters: [{ name: "PDF", extensions: ["pdf", "PDF"] }] });
    if (typeof path === "string") await load(slot, path);
  };

  const same = !!files.a && files.a.id === files.b?.id;
  const share = progress && progress.total ? Math.min(100, (progress.current / progress.total) * 100) : 0;

  const card = (slot: Slot) => {
    const file = files[slot];
    const bad = problem[slot];
    return (
      <section aria-label={t(NAMES[slot])} className="flex flex-col gap-3 min-w-0 border border-line-strong rounded-md bg-panel p-5">
        <span className="label !text-text">{t(NAMES[slot])}</span>
        <div className="min-h-[42px] num text-[12px]">
          {file ? (
            <>
              <div className="truncate text-text" title={file.path}>
                {file.name}
              </div>
              <div className="text-muted">
                {tn(file.pages.length, "1 page", "{n} pages")} · {formatBytes(file.size)}
              </div>
            </>
          ) : (
            <span className="text-dim">{t("No file chosen")}</span>
          )}
        </div>
        {used.length > 0 && (
          <select
            className="field !font-sans cursor-pointer"
            aria-label={t("{side}: open file", { side: t(NAMES[slot]) })}
            disabled={running}
            value={used.some((s) => s.id === file?.id) ? file?.id : ""}
            onChange={(e) => {
              const s = used.find((s) => s.id === e.target.value);
              if (s) put(slot, s);
            }}
          >
            <option value="" disabled>
              {t("From the open files…")}
            </option>
            {used.map((s) => (
              <option key={s.id} value={s.id}>
                {s.name}
              </option>
            ))}
          </select>
        )}
        <Button disabled={running || opening !== null} onClick={() => choose(slot)}>
          <FolderOpen size={14} strokeWidth={1.5} /> {opening === slot ? t("Opening…") : t("Choose file")}
        </Button>
        {bad && <p className="text-[11px] text-err break-words">{bad.message}</p>}
        {bad?.locked && <Unlock onUnlock={(pw) => load(slot, bad.locked!, pw)} />}
      </section>
    );
  };

  return (
    <div className="flex-1 min-h-0 overflow-y-auto flex items-center justify-center p-6">
      <div className="flex flex-col gap-5 w-full max-w-[820px]">
        <div className="grid grid-cols-[minmax(0,1fr)_auto_minmax(0,1fr)] items-center gap-3">
          {card("a")}
          <IconButton label={t("Swap the two files")} disabled={running || (!files.a && !files.b)} onClick={swap}>
            <ArrowLeftRight size={14} strokeWidth={1.5} />
          </IconButton>
          {card("b")}
        </div>
        {running ? (
          <div className="flex items-center gap-4" role="status">
            <div className="flex-1 h-[2px] bg-raised overflow-hidden">
              <div className="h-full bg-accent transition-[width] duration-200" style={{ width: `${Math.max(3, share)}%` }} />
            </div>
            <span className="num text-[11px] text-accent uppercase tracking-[0.12em] whitespace-nowrap">
              {t(STAGES[progress?.stage ?? "read"] ?? STAGES.compare)}
              {progress && progress.total > 1 ? ` ${progress.current}/${progress.total}` : ""}
            </span>
            <Button variant="danger" onClick={() => api.cancelCompare()}>
              {t("Cancel")}
            </Button>
          </div>
        ) : (
          <div className="flex items-center gap-4">
            <p className="flex-1 text-[11px] text-muted">
              {same
                ? t("Both sides are the same file. Choose another one for one side.")
                : t("The files are compared as they are saved. Edits in the workspace are not part of it, and nothing is changed. Scans are compared by how they look.")}
            </p>
            <Button variant="primary" className="h-10 px-6" disabled={!pdfium || !files.a || !files.b || same || opening !== null} title={pdfium ? undefined : t("Needs pdfium")} onClick={run}>
              {t("Compare")}
            </Button>
          </div>
        )}
        {error && <p className="text-[12px] text-err">{error}</p>}
      </div>
    </div>
  );
}

function Unlock({ onUnlock }: { onUnlock: (password: string) => void }) {
  const [password, setPassword] = useState("");
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (password) onUnlock(password);
  };
  return (
    <form className="flex gap-2" onSubmit={submit}>
      <input type="password" className="field" placeholder={t("password")} aria-label={t("Password")} value={password} onChange={(e) => setPassword(e.target.value)} autoComplete="off" />
      <Button size="sm" type="submit" disabled={!password}>
        {t("Open")}
      </Button>
    </form>
  );
}

const ROW = 40;

function Result({ report, files, onKey }: { report: CompareReport; files: Record<Slot, SourceInfo>; onKey: MutableRefObject<((e: KeyboardEvent) => void) | null> }) {
  const steps = useMemo(() => compareSteps(report.rows), [report]);
  const [at, setAt] = useState<{ row: number; step: number | null }>({ row: steps[0]?.row ?? 0, step: steps.length ? 0 : null });
  const [onlyChanges, setOnlyChanges] = useState(true);
  const [zoom, setZoom] = useState<"fit" | "100">("fit");
  const row = report.rows[at.row];
  const step = at.step === null ? null : steps[at.step];

  const go = (n: number) => {
    if (steps[n]) setAt({ row: steps[n].row, step: n });
  };
  // From a page without differences, on to the nearest one that has some.
  const next = at.step !== null ? at.step + 1 : steps.findIndex((s) => s.row > at.row);
  const previous = at.step !== null ? at.step - 1 : steps.reduce((found, s, i) => (s.row < at.row ? i : found), -1);
  onKey.current = (e) => {
    if (e.ctrlKey || e.metaKey || e.altKey) return;
    if (e.key === "ArrowRight" || e.key === "n") go(next);
    else if (e.key === "ArrowLeft" || e.key === "p") go(previous);
    else return;
    e.preventDefault();
  };
  useEffect(() => () => void (onKey.current = null), [onKey]);

  const shown = useMemo(() => report.rows.map((_, i) => i).filter((i) => !onlyChanges || !steps.length || report.rows[i].kind !== "same"), [report, onlyChanges, steps]);
  const list = useRef<HTMLDivElement>(null);
  const v = useVirtualizer({ count: shown.length, getScrollElement: () => list.current, estimateSize: () => ROW, overscan: 10 });
  useEffect(() => {
    const i = shown.indexOf(at.row);
    if (i >= 0) v.scrollToIndex(i, { align: "auto" });
  }, [at.row, shown]);

  // Scrolling one page takes the other along by the same distance.
  const panes = useRef(new Map<HTMLElement, { x: number; y: number }>());
  const scrolled = useCallback((el: HTMLElement) => {
    const before = panes.current.get(el) ?? { x: 0, y: 0 };
    const [dx, dy] = [el.scrollLeft - before.x, el.scrollTop - before.y];
    panes.current.set(el, { x: el.scrollLeft, y: el.scrollTop });
    if (!dx && !dy) return;
    for (const other of panes.current.keys()) {
      if (other === el) continue;
      other.scrollBy(dx, dy);
      panes.current.set(other, { x: other.scrollLeft, y: other.scrollTop });
    }
  }, []);

  const { toast, fail } = useWorkspace();
  const [saving, setSaving] = useState(false);
  const [saved, setSaved] = useState<string | null>(null);
  const saveAs = async () => {
    const chosen = await save({ title: t("Save comparison"), defaultPath: comparisonPath(files.b.path), filters: [{ name: "PDF", extensions: ["pdf"] }] });
    if (!chosen) return;
    // The file window has asked about replacing a file, but only under the name typed there.
    const named = chosen.toLowerCase().endsWith(".pdf");
    const path = named ? chosen : `${chosen}.pdf`;
    setSaving(true);
    try {
      await api.saveComparison(files.a.id, files.b.id, comparisonSheets(shown.map((i) => report.rows[i])), comparisonLabels(), path, named);
      setSaved(path);
      toast("ok", t("Saved {name}", { name: basename(path) }));
    } catch (e) {
      fail(e, { files: [path] });
    } finally {
      setSaving(false);
    }
  };

  const summary = summarizeReport(report);
  const change = step?.change == null ? null : row.changes[step.change];

  return (
    <>
      <div className="flex-1 min-h-0 grid grid-cols-[200px_minmax(0,1fr)]">
        <aside className="flex flex-col min-h-0 border-r border-line bg-panel">
          <div className="flex flex-col gap-2 px-3 py-3 border-b border-line">
            <p className={cx("num text-[11px]", steps.length ? "text-text" : "text-ok")} role="status">
              {summary.title}
            </p>
            {summary.note && <p className="text-[11px] text-muted">{summary.note}</p>}
            {steps.length > 0 && (
              <Chip checked={onlyChanges} onChange={setOnlyChanges}>
                {t("Only differences")}
              </Chip>
            )}
          </div>
          <div className="order-last flex flex-col gap-2 px-3 py-3 border-t border-line">
            <Button
              size="sm"
              disabled={saving}
              onClick={saveAs}
              title={onlyChanges && steps.length ? t("Both versions side by side with the marks, only pages with differences") : t("Both versions side by side with the marks, all pages")}
            >
              <Download size={14} strokeWidth={1.5} /> {saving ? t("Saving…") : t("Save as PDF")}
            </Button>
            {saved && (
              <button type="button" className="num text-[11px] text-muted hover:text-text underline text-left truncate" title={saved} onClick={() => api.revealComparison().catch(fail)}>
                {basename(saved)}
              </button>
            )}
          </div>
          <div ref={list} className="flex-1 min-h-0 overflow-y-auto">
            <div className="relative" style={{ height: v.getTotalSize() }}>
              {v.getVirtualItems().map((item) => {
                const i = shown[item.index];
                const r = report.rows[i];
                return (
                  <button
                    key={i}
                    type="button"
                    aria-current={i === at.row}
                    onClick={() => {
                      const s = steps.findIndex((s) => s.row === i);
                      setAt({ row: i, step: s >= 0 ? s : null });
                    }}
                    className={cx("absolute left-0 right-0 flex items-center gap-2 px-3 border-l-2 text-left", i === at.row ? "border-accent bg-raised" : "border-transparent hover:bg-raised/50")}
                    style={{ top: item.start, height: ROW }}
                  >
                    <span className="num text-[11px] text-text w-[82px] shrink-0 whitespace-nowrap">
                      {r.a === null ? "·" : r.a + 1} <span className="text-dim">→</span> {r.b === null ? "·" : r.b + 1}
                    </span>
                    <span className={cx("num text-[11px] uppercase tracking-[0.08em]", TAGS[r.kind].tone)}>
                      {t(TAGS[r.kind].label)}
                      {r.changes.length > 0 && ` ${r.changes.length}`}
                    </span>
                  </button>
                );
              })}
            </div>
          </div>
        </aside>
        <div className="grid grid-cols-2 min-w-0 min-h-0">
          <Pane side="a" file={files.a} page={row?.a ?? null} row={row} current={step} zoom={zoom} panes={panes.current} onScroll={scrolled} />
          <Pane side="b" file={files.b} page={row?.b ?? null} row={row} current={step} zoom={zoom} panes={panes.current} onScroll={scrolled} />
        </div>
      </div>
      <footer className="flex items-center gap-4 h-16 px-4 border-t border-line shrink-0">
        <Segmented
          ariaLabel={t("Zoom")}
          size="sm"
          value={zoom}
          onChange={setZoom}
          options={[
            { value: "fit", label: t("Fit") },
            { value: "100", label: "100%" },
          ]}
        />
        <div className="flex-1 min-w-0 num text-[12px] text-muted" aria-live="polite">
          <Detail row={row} change={change} />
        </div>
        {steps.length > 0 && (
          <div className="flex items-center gap-3 shrink-0">
            <Button disabled={!steps[previous]} onClick={() => go(previous)} title={t("Previous difference (←)")}>
              <ChevronLeft size={14} strokeWidth={1.5} /> {t("Previous")}
            </Button>
            <span className="num text-[12px] text-text whitespace-nowrap">
              {at.step === null ? "–" : at.step + 1} / {steps.length}
            </span>
            <Button variant="primary" disabled={!steps[next]} onClick={() => go(next)} title={t("Next difference (→)")}>
              {t("Next")} <ChevronRight size={14} strokeWidth={1.5} />
            </Button>
          </div>
        )}
      </footer>
    </>
  );
}

function Detail({ row, change }: { row: CompareRow | undefined; change: CompareRow["changes"][number] | null }) {
  if (!row) return null;
  if (change?.kind === "text")
    return (
      <span className="block max-h-10 overflow-hidden leading-5" title={`${change.before || t("(nothing)")} → ${change.after || t("(nothing)")}`}>
        {change.before && <del className="text-err decoration-err/60">{change.before}</del>}
        {change.before && change.after && <span className="text-dim"> → </span>}
        {change.after && <ins className="text-ok no-underline">{change.after}</ins>}
      </span>
    );
  if (change) return <>{t("Looks different here: a picture, line, colour or font")}</>;
  return <>{describePage(row) ?? describeUnchanged(row)}</>;
}

function Pane({
  side,
  file,
  page,
  row,
  current,
  zoom,
  panes,
  onScroll,
}: {
  side: Slot;
  file: SourceInfo;
  page: number | null;
  row: CompareRow | undefined;
  current: CompareStep | null;
  zoom: "fit" | "100";
  /** Last known scroll position of both panes. */
  panes: Map<HTMLElement, { x: number; y: number }>;
  onScroll: (el: HTMLElement) => void;
}) {
  const { fail } = useWorkspace();
  const ref = useRef<HTMLDivElement>(null);
  const [size, setSize] = useState({ w: 400, h: 600 });
  const [image, setImage] = useState<{ key: string; url: string } | null>(null);
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const ro = new ResizeObserver(([e]) => setSize({ w: e.contentRect.width, h: e.contentRect.height }));
    ro.observe(el);
    panes.set(el, { x: el.scrollLeft, y: el.scrollTop });
    return () => {
      ro.disconnect();
      panes.delete(el);
    };
  }, [panes]);

  const info = page === null ? undefined : file.pages[page];
  const [wPt, hPt] = [info?.widthPt ?? 595, info?.heightPt ?? 842];
  const scale = zoom === "fit" ? Math.max(0.05, Math.min((size.w - 32) / wPt, (size.h - 32) / hPt)) : 96 / 72;
  const [w, h] = [Math.round(wPt * scale), Math.round(hPt * scale)];
  const renderW = Math.min(4000, Math.ceil((w * (window.devicePixelRatio || 1)) / 128) * 128);
  const key = `${file.id}:${page}:${renderW}`;
  useEffect(() => {
    if (page === null) return;
    let live = true;
    const timer = setTimeout(() => {
      api
        .renderPage(file.id, page, renderW, 0)
        .then((url) => live && setImage({ key, url }))
        .catch((e) => live && fail(e));
    }, 40);
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [key]);

  // Brings the current difference into view when the page is larger than the pane.
  const change = current?.change == null ? null : row?.changes[current.change];
  const target: NormRect | undefined = change?.[side][0] ?? change?.[side === "a" ? "b" : "a"][0];
  useEffect(() => {
    const el = ref.current;
    if (zoom === "fit" || !target || !el) return;
    el.scrollTo({ left: Math.max(0, (target.x + target.w / 2) * w - size.w / 2), top: Math.max(0, (target.y + target.h / 2) * h - size.h / 2) });
    panes.set(el, { x: el.scrollLeft, y: el.scrollTop });
  }, [current, zoom, page]);

  const tone = side === "a" ? "border-err bg-err/20" : "border-ok bg-ok/20";
  return (
    <section aria-label={t(NAMES[side])} className={cx("flex flex-col min-w-0 min-h-0", side === "b" && "border-l border-line")}>
      <div className="flex items-center gap-2 h-8 px-3 border-b border-line shrink-0">
        <span className="label">{t(NAMES[side])}</span>
        <span className="ml-auto num text-[11px] text-muted">{page === null ? "—" : `${page + 1} / ${file.pages.length}`}</span>
      </div>
      <div ref={ref} onScroll={(e) => onScroll(e.currentTarget)} className="flex-1 min-h-0 overflow-auto bg-[#07090b]">
        {page === null ? (
          <div className="h-full flex items-center justify-center p-6 text-center text-[12px] text-dim">{side === "a" ? t("This page is not in the first file") : t("This page is not in the second file")}</div>
        ) : (
          <div className="min-w-full min-h-full flex items-center justify-center p-4" style={{ width: w + 32, height: h + 32 }}>
            <div className="relative bg-white shrink-0" style={{ width: w, height: h }}>
              {image && image.key.startsWith(`${file.id}:${page}:`) ? (
                <img src={image.url} alt="" draggable={false} className="absolute inset-0 w-full h-full" />
              ) : (
                <div className="absolute inset-0 flex items-center justify-center text-[#999] text-[12px]">{t("Rendering…")}</div>
              )}
              {row?.changes.map((c, i) =>
                c[side].map((r, k) => (
                  <div
                    key={`${i}:${k}`}
                    data-mark={c.kind}
                    className={cx("absolute border", c.kind === "visual" ? "border-warn bg-warn/15" : tone, i === current?.change && "outline-2 outline-offset-1 outline-accent")}
                    style={pct(r)}
                  />
                )),
              )}
            </div>
          </div>
        )}
      </div>
    </section>
  );
}
