import { useCallback, useEffect, useMemo, useReducer, useRef, useState } from "react";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { api, errorMessage, events, type EngineStatus } from "./lib/api";
import { WorkspaceContext, type Toast, type Workspace } from "./lib/context";
import { basename, isOffice, isOpenable } from "./lib/format";
import { maySleep, onFinish, playDone, savedWhenDone, type Outcome } from "./lib/finish";
import { applyLanguage, msg, saveLanguage, savedLanguage, t, tn, type Language } from "./lib/i18n";
import { tm } from "./lib/messages";
import { initialState, reducer, reportContext, thumbKey } from "./lib/store";
import { useUnfinished } from "./lib/unfinished";
import { CompareView } from "./components/CompareView";
import { ManyFiles } from "./components/ManyFiles";
import { Question } from "./components/Question";
import { Toolbar } from "./components/Toolbar";
import { ActionFooter } from "./components/ActionFooter";
import { DropOverlay } from "./components/DropOverlay";
import { SleepCountdown } from "./components/SleepCountdown";
import { Toasts } from "./components/Toasts";
import { ProblemFiles, RestoreBar } from "./components/Unfinished";
import { PageGrid } from "./components/simple/PageGrid";
import { ControlStrip } from "./components/simple/ControlStrip";
import { SelectionBar } from "./components/simple/SelectionBar";
import { AdvancedView } from "./components/advanced/AdvancedView";

/** "on": ask GitHub at the start whether there is a newer version. */
const UPDATE_KEY = "pdf-anvil.updateNotice";

export default function App() {
  const [state, dispatch] = useReducer(reducer, undefined, initialState);
  const [toasts, setToasts] = useState<Toast[]>([]);
  const [dragOver, setDragOver] = useState(false);
  const [busy, setBusy] = useState(false);
  const [engine, setEngine] = useState<EngineStatus | null>(null);
  const toastId = useRef(0);
  const [comparing, setComparing] = useState(false);
  const [many, setMany] = useState(false);
  // What covers the workspace also takes the files dropped on the window.
  const covered = comparing || many;
  const coveredRef = useRef(false);
  coveredRef.current = covered;
  const openMany = useCallback(() => setMany(true), []);
  const closeMany = useCallback(() => setMany(false), []);
  const coverDrop = useRef<((paths: string[]) => void) | null>(null);
  const closeCompare = useCallback(() => setComparing(false), []);

  const toast = useCallback((kind: Toast["kind"], message: string) => {
    const id = ++toastId.current;
    setToasts((all) => [...all.slice(-3), { id, kind, message }]);
    setTimeout(() => setToasts((all) => all.filter((x) => x.id !== id)), kind === "error" ? 9000 : 5000);
  }, []);

  const stateRef = useRef(state);
  stateRef.current = state;

  const fail = useCallback((e: unknown, about: { prefix?: string; files?: string[] } = {}) => {
    const [prefix, message] = [about.prefix, errorMessage(e)];
    const id = ++toastId.current;
    setToasts((all) => [...all.slice(-3), { id, kind: "error", message: `${prefix ? `${t(prefix)}: ` : ""}${tm(message)}` }]);
    setTimeout(() => setToasts((all) => all.filter((x) => x.id !== id)), 15000);
    // In English, whatever the app speaks. Fetched now, as the clipboard may only be written to right after the click.
    const s = stateRef.current;
    api
      .errorReport(`${prefix ? `${prefix}: ` : ""}${message}`, [s.outputPath, ...(about.files ?? [])].filter(Boolean), reportContext(s))
      .then((report) => setToasts((all) => all.map((x) => (x.id === id ? { ...x, report } : x))))
      .catch(() => {});
  }, []);

  // Counts what the user starts, so a countdown to sleep notices new work.
  const work = useRef(0);
  const [sleepAfter, setSleepAfter] = useState<number | null>(null);
  const start = useCallback((on: boolean) => {
    if (on) work.current++;
    setBusy(on);
  }, []);
  const finished = useCallback(
    (outcome: Outcome) => {
      const now = onFinish(savedWhenDone(), outcome);
      if (now.sound) playDone();
      if (now.openFolder) api.revealOutput().catch(fail);
      if (now.sleep) setSleepAfter(work.current);
    },
    [fail],
  );
  const sleeping = sleepAfter !== null && maySleep({ atEnd: sleepAfter, now: work.current, busy });

  const stepHistory = useCallback(
    (type: "undo" | "redo") => {
      const s = stateRef.current;
      const stack = type === "undo" ? s.past : s.future;
      if (!stack.length) return;
      dispatch({ type });
      const label = t(stack[stack.length - 1].label);
      toast("info", type === "undo" ? t("Undid: {label}", { label }) : t("Redid: {label}", { label }));
    },
    [toast],
  );

  /** No office program was found for Word, Excel and PowerPoint files. */
  const [noOffice, setNoOffice] = useState(false);

  const unfinished = useUnfinished(state, stateRef, dispatch, toast, fail);

  const openPaths = useCallback(
    async (paths: string[], password?: string) => {
      const files = paths.filter(isOpenable);
      if (!files.length) {
        if (paths.length) toast("error", t("Only PDFs, photos (JPEG, PNG), Word, Excel and PowerPoint files can be added"));
        return;
      }
      // An office program needs some seconds, so this stays until it is done.
      const documents = files.filter(isOffice).length;
      const waiting = documents ? ++toastId.current : 0;
      if (waiting) setToasts((all) => [...all.slice(-3), { id: waiting, kind: "info", message: tn(documents, "Turning 1 document into a PDF…", "Turning {n} documents into PDFs…") }]);
      try {
        work.current++;
        const r = await api.openFiles(files, stateRef.current.settings.pictures, password);
        if (r.sources.length) {
          dispatch({ type: "addSources", sources: r.sources });
          if (!stateRef.current.outputPath) {
            dispatch({ type: "outputPath", path: await api.suggestOutputPath(r.sources[0].path) });
          }
        }
        for (const f of r.failed) {
          if (f.code === "office_missing") {
            setNoOffice(true);
            continue;
          }
          fail(f.code === "password" ? { message: msg("This PDF is password protected. Open it under Advanced › Password protection") } : f, { prefix: basename(f.path), files: [f.path] });
        }
      } catch (e) {
        fail(e, { files });
      } finally {
        if (waiting) setToasts((all) => all.filter((x) => x.id !== waiting));
      }
    },
    [toast, fail],
  );

  // Thumbnails stream in from the rayon pool; batch them per animation frame.
  useEffect(() => {
    let pending: [string, string][] = [];
    let raf = 0;
    const un = events.thumbReady((thumb) => {
      pending.push([thumbKey(thumb.sourceId, thumb.pageIndex), thumb.dataUrl]);
      if (!raf)
        raf = requestAnimationFrame(() => {
          dispatch({ type: "thumbs", entries: pending });
          pending = [];
          raf = 0;
        });
    });
    return () => {
      cancelAnimationFrame(raf);
      void un.then((f) => f());
    };
  }, []);

  const take = useCallback(
    (paths: string[]) => {
      if (coveredRef.current) coverDrop.current?.(paths);
      else void openPaths(paths);
    },
    [openPaths],
  );

  // Full-window drag-and-drop of files.
  useEffect(() => {
    const un = getCurrentWebview().onDragDropEvent((e) => {
      const p = e.payload;
      if (p.type === "enter" || p.type === "over") setDragOver(true);
      else if (p.type === "leave") setDragOver(false);
      else if (p.type === "drop") {
        setDragOver(false);
        take(p.paths);
      }
    });
    return () => void un.then((f) => f());
  }, [take]);

  // Files opened with the app, also the ones from before this window was ready.
  useEffect(() => {
    const ask = () => void api.takeOpened().then((paths) => paths.length && take(paths));
    const un = events.opened(ask);
    void un.then(ask);
    return () => void un.then((f) => f());
  }, [take]);

  useEffect(() => {
    api.engineStatus().then(setEngine).catch(() => setEngine(null));
  }, []);

  // Undo / redo of page edits; text fields keep their own.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!(e.ctrlKey || e.metaKey) || e.altKey) return;
      const t = e.target;
      if (t instanceof HTMLTextAreaElement || (t instanceof HTMLInputElement && t.type !== "checkbox" && t.type !== "range")) return;
      const key = e.key.toLowerCase();
      const type = key === "z" ? (e.shiftKey ? "redo" : "undo") : key === "y" ? "redo" : null;
      if (!type) return;
      e.preventDefault();
      stepHistory(type);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [stepHistory]);

  const [lang, setLang] = useState(savedLanguage);
  const setLanguage = useCallback((next: Language) => {
    saveLanguage(next);
    applyLanguage(next);
    setLang(next);
  }, []);

  const [updateNotice, setNotice] = useState(() => localStorage.getItem(UPDATE_KEY) === "on");
  const setUpdateNotice = useCallback((on: boolean) => {
    if (on) localStorage.setItem(UPDATE_KEY, "on");
    else localStorage.removeItem(UPDATE_KEY);
    setNotice(on);
  }, []);

  const ws: Workspace = useMemo(() => ({ state, dispatch, toast, fail, finished, unfinished, openMany, openPaths, pdfium: engine?.pdfium ?? false, language: lang, setLanguage, updateNotice, setUpdateNotice, busy, setBusy: start }), [state, toast, fail, finished, unfinished, openPaths, engine, lang, setLanguage, updateNotice, setUpdateNotice, busy, start]);

  return (
    <WorkspaceContext.Provider value={ws}>
      {/* Out of reach, not gone, while something covers it. */}
      <div className="h-full flex flex-col" ref={(el) => void el?.toggleAttribute("inert", covered)}>
        <Toolbar stepHistory={stepHistory} onCompare={() => setComparing(true)} />
        {engine && !engine.pdfium && (
          <div className="px-4 py-2 border-b border-err/40 bg-err/10 text-[12px] text-[#fbcfe8]">
            <strong className="num text-err">{t("Part of the app is missing (pdfium)")}</strong> {t("Previews and text recognition do not work; merging, compression and redaction still do. Install the app again.")}
          </div>
        )}
        <RestoreBar work={unfinished} />
        <main className="flex-1 min-h-0 flex flex-col">
          {state.mode === "simple" ? (
            <>
              {state.pages.length > 0 && <SelectionBar />}
              <div className="flex-1 min-h-0">
                <PageGrid />
              </div>
              <ControlStrip />
            </>
          ) : (
            <AdvancedView engine={engine} refreshEngine={() => api.engineStatus().then(setEngine)} />
          )}
        </main>
        <ActionFooter />
      </div>
      {comparing && <CompareView onClose={closeCompare} drop={coverDrop} />}
      {many && <ManyFiles onClose={closeMany} drop={coverDrop} />}
      {dragOver && <DropOverlay comparing={comparing} many={many} />}
      <ProblemFiles work={unfinished} />
      {noOffice && (
        <Question
          text={t("Word, Excel and PowerPoint files are turned into PDFs by an office program on this computer, but none was found. LibreOffice is free. On Windows, Microsoft Office works too, on a Mac also Pages, Numbers and Keynote. Install one, then add the files again.")}
          yes={t("Get LibreOffice")}
          no={t("Close")}
          onAnswer={(yes) => {
            setNoOffice(false);
            if (yes) api.openOfficePage().catch(fail);
          }}
        />
      )}
      {sleeping && (
        <SleepCountdown
          onCancel={() => setSleepAfter(null)}
          onEnd={() => {
            setSleepAfter(null);
            if (maySleep({ atEnd: sleepAfter, now: work.current, busy })) api.sleepNow().catch(fail);
          }}
        />
      )}
      <Toasts toasts={toasts} dismiss={(id) => setToasts((all) => all.filter((x) => x.id !== id))} />
    </WorkspaceContext.Provider>
  );
}
