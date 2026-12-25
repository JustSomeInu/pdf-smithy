// Follows the workspace and notes unfinished work on disk; offers and opens what was noted.
import { useCallback, useEffect, useRef, useState, type Dispatch, type RefObject } from "react";
import { api, type FileProblem, type Offer } from "./api";
import { t } from "./i18n";
import { LEFT_OUT, fromProject, keepsUnfinished, storeKeepsUnfinished, toProject, worthKeeping } from "./project";
import type { Action, State } from "./store";

export interface Unfinished {
  offer: Offer | null;
  /** Files of a project being opened that cannot be used. */
  problems: { path: string | null; list: FileProblem[]; passwords: Record<number, string> } | null;
  /** Opens a project file or, with null, the unfinished work. */
  open: (path: string | null, passwords?: Record<number, string>, withoutProblems?: boolean) => Promise<void>;
  closeProblems: () => void;
  discard: () => void;
  save: (path: string) => Promise<void>;
  keep: boolean;
  setKeep: (on: boolean) => void;
  /** The work has been exported as it was then. */
  exported: (state: State) => void;
}

const DELAY = 800;

export function useUnfinished(state: State, stateRef: RefObject<State>, dispatch: Dispatch<Action>, toast: (kind: "ok" | "info", message: string) => void, fail: (e: unknown, about?: { files?: string[] }) => void): Unfinished {
  const [offer, setOffer] = useState<Offer | null>(null);
  const [problems, setProblems] = useState<Unfinished["problems"]>(null);
  const [keep, setKeepState] = useState(keepsUnfinished);
  // One after the other, so that a slow note never comes after the wish to forget it.
  const line = useRef<Promise<unknown>>(Promise.resolve());
  const next = useCallback((f: () => Promise<unknown>) => (line.current = line.current.then(f, f)), []);
  const noted = useRef(false);
  const told = useRef(false);
  const finished = useRef<Pick<State, "pages" | "bookmarks"> | null>(null);
  const restored = useRef(false);

  useEffect(() => {
    if (keep) api.findUnfinished().then(setOffer, () => {});
    else void next(() => api.discardUnfinished(true, true).catch(() => {}));
  }, []);

  const worth = keep && worthKeeping(state) && !(finished.current?.pages === state.pages && finished.current.bookmarks === state.bookmarks);
  useEffect(() => {
    if (!keep) return;
    const timer = setTimeout(() => {
      if (worth) {
        noted.current = true;
        void next(async () => {
          try {
            await api.saveUnfinished(toProject(state));
            if (restored.current) await api.discardUnfinished(false, true);
            restored.current = false;
          } catch (e) {
            if (!told.current) fail(e);
            told.current = true;
          }
        });
      } else if (noted.current) {
        noted.current = false;
        void next(() => api.discardUnfinished(true, false).catch(() => {}));
      }
    }, DELAY);
    return () => clearTimeout(timer);
  }, [keep, worth, state.pages, state.bookmarks, state.settings, state.outputPath, state.signatures]);

  const open = useCallback(
    async (path: string | null, passwords: Record<number, string> = {}, withoutProblems = false) => {
      try {
        const r = await api.openProject(path, passwords, withoutProblems);
        if (!r.project) {
          setProblems({ path, list: r.problems, passwords });
          return;
        }
        setProblems(null);
        const { outputPath, leftOut } = r.project;
        dispatch({ type: "restore", work: fromProject(r.project, r.sources) });
        const first = r.sources.find((s) => s?.path);
        if (!stateRef.current?.outputPath) {
          // A project from elsewhere does not decide where files are written.
          if (path === null && outputPath) dispatch({ type: "outputPath", path: outputPath });
          else if (first) dispatch({ type: "outputPath", path: await api.suggestOutputPath(first.path) });
        }
        if (path === null) {
          setOffer(null);
          restored.current = true;
        }
        for (const what of leftOut) if (LEFT_OUT[what]) toast("info", t(LEFT_OUT[what]));
      } catch (e) {
        fail(e, { files: path ? [path] : [] });
      }
    },
    [dispatch, toast, fail],
  );

  return {
    offer: keep ? offer : null,
    problems,
    open,
    closeProblems: () => setProblems(null),
    discard: () => {
      setOffer(null);
      void next(() => api.discardUnfinished(false, true).catch(fail));
    },
    save: async (path) => {
      try {
        const leftOut = await api.saveProject(path, toProject(state));
        toast("ok", t("Project saved"));
        for (const what of leftOut) if (LEFT_OUT[what]) toast("info", t(LEFT_OUT[what]));
      } catch (e) {
        fail(e, { files: [path] });
      }
    },
    keep,
    setKeep: (on) => {
      storeKeepsUnfinished(on);
      setKeepState(on);
      if (on) return;
      noted.current = false;
      setOffer(null);
      void next(() => api.discardUnfinished(true, true).catch(fail));
    },
    exported: (s) => {
      finished.current = { pages: s.pages, bookmarks: s.bookmarks };
      noted.current = false;
      void next(() => api.discardUnfinished(true, false).catch(fail));
    },
  };
}

