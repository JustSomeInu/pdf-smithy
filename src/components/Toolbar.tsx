// Top control bar: Add / Clear, quick presets, document summary and the mode toggle.
import { Columns2, FilePlus2, Files, Redo2, Trash2, Undo2 } from "lucide-react";
import { open } from "@tauri-apps/plugin-dialog";
import { api } from "../lib/api";
import { useWorkspace } from "../lib/context";
import { formatBytes, OPENABLE } from "../lib/format";
import { t } from "../lib/i18n";
import { QUICK_PRESETS, summarize, type QuickPreset } from "../lib/store";
import { LanguageSelect } from "./LanguageSelect";
import { UpdateNotice } from "./UpdateNotice";
import { Button, IconButton, cx } from "./ui/controls";

export async function pickFiles(pdfsOnly = false): Promise<string[]> {
  const pdf = { name: "PDF", extensions: ["pdf", "PDF"] };
  const picked = await open({ title: t("Add files"), multiple: true, filters: [pdfsOnly ? pdf : { name: t("PDFs, photos and documents"), extensions: OPENABLE }] });
  if (!picked) return [];
  return Array.isArray(picked) ? picked : [picked];
}

export function Toolbar({ stepHistory, onCompare }: { stepHistory: (type: "undo" | "redo") => void; onCompare: () => void }) {
  const { state, dispatch, openPaths, openMany, toast, busy, updateNotice, language, setLanguage } = useWorkspace();
  const sum = summarize(state);

  const undo = state.past[state.past.length - 1];
  const redo = state.future[state.future.length - 1];

  const add = async () => {
    const paths = await pickFiles();
    if (paths.length) await openPaths(paths);
  };

  const clear = async () => {
    await api.clearWorkspace();
    dispatch({ type: "clear" });
  };

  const applyPreset = (p: string) => {
    if (!p) return;
    dispatch({ type: "quickPreset", preset: p as QuickPreset });
    toast("info", t("Preset: {name}", { name: t(QUICK_PRESETS[p as QuickPreset]) }));
  };

  return (
    <header className="grid grid-cols-[minmax(0,1fr)_auto_minmax(0,1fr)] items-center gap-4 h-14 px-4 border-b border-line bg-bg">
      <div className="flex items-center gap-3 max-[1320px]:gap-2 min-w-0">
        <div className="flex items-center gap-2 font-mono pr-2">
          <span className="text-accent text-lg leading-none">▮</span>
          <span className="font-semibold tracking-tight text-[14px] max-[1090px]:hidden">
            pdf<span className="text-dim">/</span>smithy
          </span>
        </div>
        <Button onClick={add} disabled={busy}>
          <FilePlus2 size={14} strokeWidth={1.5} /> {t("Add files")}
        </Button>
        <Button variant="danger" onClick={clear} disabled={busy || state.pages.length === 0} aria-label={t("Clear Workspace")}>
          <Trash2 size={14} strokeWidth={1.5} /> <span className="max-[1090px]:hidden">{t("Clear")}</span>
        </Button>
        <div className="flex gap-1 shrink-0">
          <IconButton className="!w-8 !h-8" label={undo ? t("Undo: {label} ({key})", { label: t(undo.label), key: `${t("Ctrl")}+Z` }) : t("Nothing to undo")} disabled={!undo} onClick={() => stepHistory("undo")}>
            <Undo2 size={14} strokeWidth={1.5} />
          </IconButton>
          <IconButton className="!w-8 !h-8" label={redo ? t("Redo: {label} ({key})", { label: t(redo.label), key: `${t("Ctrl")}+Shift+Z` }) : t("Nothing to redo")} disabled={!redo} onClick={() => stepHistory("redo")}>
            <Redo2 size={14} strokeWidth={1.5} />
          </IconButton>
          <Button className="!px-2 max-[1480px]:!w-8" disabled={busy} onClick={onCompare} aria-label={t("Compare two PDFs")} title={t("Compare two PDFs")}>
            <Columns2 size={14} strokeWidth={1.5} /> <span className="max-[1480px]:hidden">{t("Compare")}</span>
          </Button>
          {state.mode === "advanced" && (
            <IconButton className="!w-8 !h-8" label={t("The same steps for several PDFs, each saved as its own file")} disabled={busy} onClick={openMany}>
              <Files size={14} strokeWidth={1.5} />
            </IconButton>
          )}
        </div>
      </div>

      <div role="radiogroup" aria-label={t("Interface mode")} className="inline-flex border border-line-strong rounded-xs overflow-hidden">
        {(["simple", "advanced"] as const).map((m, i) => (
          <button
            key={m}
            type="button"
            role="radio"
            aria-checked={state.mode === m}
            onClick={() => dispatch({ type: "setMode", mode: m })}
            className={cx(
              "px-4 py-1.5 text-[11px] font-semibold uppercase tracking-[0.14em] transition-colors",
              i > 0 && "border-l border-line-strong",
              state.mode === m ? "bg-accent text-accent-ink" : "text-muted hover:text-text",
            )}
          >
            {m === "simple" ? t("Simple") : t("Advanced")}
          </button>
        ))}
      </div>

      <div className="flex items-center justify-end gap-3 min-w-0 overflow-hidden">
        <UpdateNotice on={updateNotice} />
        <select
          aria-label={t("Quick preset")}
          className="field !w-auto min-w-0 max-w-[190px] shrink !py-1.5 !font-sans cursor-pointer"
          value=""
          onChange={(e) => applyPreset(e.target.value)}
        >
          <option value="">{t("Presets…")}</option>
          {Object.entries(QUICK_PRESETS).map(([k, label]) => (
            <option key={k} value={k}>
              {t(label)}
            </option>
          ))}
        </select>
        <div className="flex items-center border border-line rounded-xs num text-[11px] text-muted whitespace-nowrap" title={t("Document summary")}>
          <span className="px-2.5 py-1.5">
            <span className="text-text">{sum.pages}</span> {sum.pages === 1 ? t("PAGE") : t("PAGES")}
          </span>
          <span className="px-2.5 py-1.5 border-l border-line">
            <span className="text-text">{formatBytes(sum.inputBytes)}</span>
          </span>
          {state.mode === "advanced" && sum.metadataFiles > 0 && (
            <span className="px-2.5 py-1.5 border-l border-line text-warn max-[1090px]:hidden" title={t("Files with Info/XMP metadata")}>
              {sum.metadataFiles} {t("META")}
            </span>
          )}
          {sum.scanned > 0 && (
            <span className="px-2.5 py-1.5 border-l border-line text-warn" title={t("Pages without a text layer")}>
              {sum.scanned} {t("SCANNED")}
            </span>
          )}
          {sum.redactions > 0 && (
            <span className="px-2.5 py-1.5 border-l border-line text-err" title={t("Active redaction boxes")}>
              {sum.redactions} {t("REDACT")}
            </span>
          )}
        </div>
        <LanguageSelect value={language} onChange={setLanguage} />
      </div>
    </header>
  );
}
