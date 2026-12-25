import { createContext, useContext, type Dispatch } from "react";
import type { Outcome } from "./finish";
import type { Language } from "./i18n";
import type { Unfinished } from "./unfinished";
import type { Action, State } from "./store";

export interface Toast {
  id: number;
  kind: "ok" | "error" | "info";
  message: string;
  /** Text for "Copy error report". */
  report?: string;
}

export interface Workspace {
  state: State;
  dispatch: Dispatch<Action>;
  toast: (kind: Toast["kind"], message: string) => void;
  /** Shows an error, with a report to copy. `files` are paths it may name. */
  fail: (e: unknown, about?: { prefix?: string; files?: string[] }) => void;
  /** An export has ended. */
  finished: (outcome: Outcome) => void;
  unfinished: Unfinished;
  /** Opens "Many files". */
  openMany: () => void;
  openPaths: (paths: string[], password?: string) => Promise<void>;
  pdfium: boolean;
  language: Language;
  setLanguage: (language: Language) => void;
  updateNotice: boolean;
  setUpdateNotice: (on: boolean) => void;
  /** An export is running. */
  busy: boolean;
  setBusy: (busy: boolean) => void;
}

export const WorkspaceContext = createContext<Workspace | null>(null);

export function useWorkspace(): Workspace {
  const ws = useContext(WorkspaceContext);
  if (!ws) throw new Error("useWorkspace outside provider");
  return ws;
}
