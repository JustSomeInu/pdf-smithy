// The same steps for several PDFs, each saved as a file of its own.
import { useEffect, useRef, useState, type MutableRefObject } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { Check, FilePlus2, FolderOpen, Minus, TriangleAlert, X } from "lucide-react";
import { api, errorCode, events, shownError, type ManyResult, type PageNumbers } from "../lib/api";
import { useWorkspace } from "../lib/context";
import { basename, formatBytes, formatDelta } from "../lib/format";
import { t, tn } from "../lib/i18n";
import { tm } from "../lib/messages";
import { defaultStamp, stampJob, stampShows, type StampSettings } from "../lib/stamp";
import { COMPRESSION_PRESETS, type CompressionPreset } from "../lib/store";
import { SizeLimit } from "./SizeLimit";
import { pickFiles } from "./Toolbar";
import { DEFAULT_NUMBERS, PageNumberFields } from "./advanced/Panels";
import { StampFields } from "./advanced/StampPanel";
import { Button, Chip, IconButton, Segmented, cx } from "./ui/controls";

const PRESETS = ["off", "balanced", "email"] as const;

export function ManyFiles({ onClose, drop }: { onClose: () => void; drop: MutableRefObject<((paths: string[]) => void) | null> }) {
  const { state, busy, setBusy, fail, finished, toast } = useWorkspace();
  const s = state.settings;
  const [files, setFiles] = useState<{ path: string; result: ManyResult | null }[]>([]);
  const [current, setCurrent] = useState<number | null>(null);
  // Starts with what is set in the workspace.
  const [preset, setPreset] = useState<Exclude<CompressionPreset, "custom">>(s.compression === "custom" ? "balanced" : s.compression);
  const [maxMb, setMaxMb] = useState(s.maxMb);
  const [strip, setStrip] = useState(s.stripMetadata);
  const [numbers, setNumbers] = useState<PageNumbers | null>(s.pageNumbers);
  const [stamp, setStamp] = useState<StampSettings | null>(s.stamp && { ...s.stamp, pages: null });
  const [last, setLast] = useState({ numbers: numbers ?? DEFAULT_NUMBERS, stamp: stamp ?? defaultStamp(t("DRAFT")) });
  const [folder, setFolder] = useState("");
  const [suffix, setSuffix] = useState(() => t("-new"));

  const add = (paths: string[]) => {
    const pdfs = paths.filter((p) => p.toLowerCase().endsWith(".pdf"));
    if (paths.length && !pdfs.length) toast("error", t("Only PDFs can be added here"));
    setFiles((all) => [...all, ...[...new Set(pdfs)].filter((p) => !all.some((f) => f.path === p)).map((path) => ({ path, result: null }))]);
  };
  useEffect(() => {
    drop.current = (paths) => void (busy || add(paths));
    return () => {
      drop.current = null;
    };
  });

  const busyRef = useRef(busy);
  busyRef.current = busy;
  useEffect(() => {
    // The page behind keeps its own keys to itself.
    const listen = (e: KeyboardEvent) => {
      e.stopPropagation();
      if (e.key === "Escape" && !busyRef.current) onClose();
    };
    window.addEventListener("keydown", listen, true);
    return () => window.removeEventListener("keydown", listen, true);
  }, [onClose]);
  useEffect(() => {
    const un = events.manyProgress(({ file, result }) => {
      if (result) setFiles((all) => all.map((f, i) => (i === file ? { ...f, result } : f)));
      else setCurrent(file);
    });
    return () => void un.then((f) => f());
  }, []);

  const pickFolder = async () => {
    const picked = await open({ directory: true, title: t("Folder for the new files"), defaultPath: folder || undefined });
    if (typeof picked === "string") setFolder(picked);
    return typeof picked === "string" ? picked : null;
  };

  const run = async () => {
    const into = folder || (await pickFolder());
    if (!into) return;
    setFiles((all) => all.map((f) => ({ ...f, result: null })));
    setBusy(true);
    try {
      const { dpi, quality } = COMPRESSION_PRESETS[preset];
      const results = await api.exportMany(files.map((f) => f.path), {
        folder: into,
        suffix,
        compression: preset === "off" ? null : { maxDpi: dpi, jpegQuality: quality, grayscale: false },
        maxBytes: maxMb ? Math.round(maxMb * 1_000_000) : null,
        stripMetadata: strip,
        pageNumbers: numbers,
        stamp: stampJob(stamp, Array.from({ length: 9999 }, (_, i) => i)),
      });
      setFiles((all) => all.map((f, i) => ({ ...f, result: results[i] ?? null })));
      const saved = results.filter((r) => r.output).length;
      const failed = results.filter((r) => r.error && r.error.code !== "cancelled").length;
      const cancelled = results.some((r) => r.error?.code === "cancelled");
      setBusy(false);
      finished(cancelled ? "cancelled" : failed ? "failed" : "done");
      if (cancelled) toast("info", tn(saved, "Cancelled. One file was already saved.", "Cancelled. {n} files were already saved."));
      else if (failed) toast("error", t("{saved} saved, {failed} not. The list says why.", { saved, failed }));
      else toast("ok", tn(saved, "Saved one file", "Saved {n} files"));
    } catch (e) {
      setBusy(false);
      finished("failed");
      if (errorCode(e) !== "cancelled") fail(e);
    } finally {
      setBusy(false);
      setCurrent(null);
    }
  };

  const nothing = preset === "off" && !maxMb && !strip && !numbers && !stampShows(stamp);
  return (
    <div role="dialog" aria-modal="true" aria-label={t("Many files")} className="fixed inset-0 z-30 flex flex-col bg-bg">
      <header className="flex items-center gap-3 h-14 px-4 border-b border-line shrink-0">
        <span className="label !text-text">{t("Many files")}</span>
        <span className="text-[12px] text-muted truncate">{t("The same steps for several PDFs. Each is saved as a new file, the originals stay as they are.")}</span>
        <IconButton className="ml-auto shrink-0" label={t("Close (Esc)")} disabled={busy} onClick={onClose}>
          <X size={14} strokeWidth={1.5} />
        </IconButton>
      </header>

      <div className="flex-1 min-h-0 grid grid-cols-[1fr_360px]">
        <section className="flex flex-col min-h-0 min-w-0">
          <div className="flex items-center gap-2 h-11 px-4 border-b border-line">
            <Button size="sm" disabled={busy} onClick={async () => add(await pickFiles(true))}>
              <FilePlus2 size={12} strokeWidth={1.5} /> {t("Add files")}
            </Button>
            <Button size="sm" variant="ghost" disabled={busy || !files.length} onClick={() => setFiles([])}>
              {t("Clear")}
            </Button>
            <span className="ml-auto num text-[11px] text-muted">{tn(files.length, "1 file", "{n} files")}</span>
          </div>
          {files.length ? (
            <ul className="flex-1 min-h-0 overflow-y-auto m-0 p-0 list-none">
              {files.map((f, i) => (
                <FileRow key={f.path} path={f.path} result={f.result} running={busy && current === i} remove={busy ? undefined : () => setFiles((all) => all.filter((x) => x !== f))} />
              ))}
            </ul>
          ) : (
            <p className="m-auto text-[12px] text-muted">{t("Drop PDFs here or add them above.")}</p>
          )}
        </section>

        <aside className={cx("border-l border-line bg-panel overflow-y-auto p-4 flex flex-col gap-5", busy && "off")} ref={(el) => void el?.toggleAttribute("inert", busy)}>
          <div className="flex flex-col gap-1.5">
            <span className="label">{t("Compression")}</span>
            <Segmented ariaLabel={t("Compression")} size="sm" value={preset} onChange={setPreset} options={PRESETS.map((value) => ({ value, label: t(COMPRESSION_PRESETS[value].label) }))} />
            <SizeLimit mb={maxMb} set={setMaxMb} />
          </div>
          <Chip checked={strip} onChange={setStrip}>
            {t("Remove document details")} <span className="text-dim text-[11px]">{t("author, dates")}</span>
          </Chip>
          <div className="flex flex-col gap-3">
            <Chip checked={!!numbers} onChange={(on) => setNumbers(on ? last.numbers : null)}>
              {t("Page numbers")}
            </Chip>
            {numbers && <PageNumberFields numbers={numbers} set={(patch) => (setNumbers({ ...numbers, ...patch }), setLast((l) => ({ ...l, numbers: { ...numbers, ...patch } })))} />}
          </div>
          <div className="flex flex-col gap-3">
            <Chip checked={!!stamp} onChange={(on) => setStamp(on ? last.stamp : null)}>
              {t("Stamp")}
            </Chip>
            {stamp && <StampFields stamp={stamp} set={(patch) => (setStamp({ ...stamp, ...patch }), setLast((l) => ({ ...l, stamp: { ...stamp, ...patch } })))} />}
          </div>
        </aside>
      </div>

      <footer className="relative flex items-center gap-4 h-16 px-4 border-t border-line shrink-0">
        {busy && (
          <div className="absolute left-0 right-0 top-0 h-[2px] bg-raised overflow-hidden">
            <div className="h-full bg-accent transition-[width] duration-200" style={{ width: `${Math.max(2, ((current ?? 0) / files.length) * 100)}%` }} />
          </div>
        )}
        <div className="flex-1 flex flex-col min-w-0">
          <span className="label">{t("Save in folder")}</span>
          <button type="button" onClick={pickFolder} disabled={busy} title={folder} className="flex items-center gap-2 min-w-0 text-left num text-[12px] text-muted hover:text-text disabled:opacity-50">
            <FolderOpen size={14} strokeWidth={1.5} className="shrink-0" />
            <span className={cx("truncate", folder && "text-text")}>{folder || t("Choose a folder…")}</span>
          </button>
        </div>
        <label className="flex flex-col gap-0.5 text-[12px] text-muted" title={t("If a name is taken, a number is added. Nothing is overwritten.")}>
          <span className="label">{t("Added to the name")}</span>
          <input type="text" className="field !w-40 !py-1" maxLength={40} disabled={busy} value={suffix} onChange={(e) => setSuffix(e.target.value)} spellCheck={false} />
        </label>
        {busy ? (
          <>
            <span className="num text-[11px] text-accent whitespace-nowrap">
              {(current ?? 0) + 1}/{files.length}
            </span>
            <Button variant="danger" onClick={() => api.cancelExport()}>
              {t("Cancel")}
            </Button>
          </>
        ) : (
          <Button variant="primary" className="h-10 px-6" disabled={!files.length || nothing} title={nothing ? t("Choose at least one step") : undefined} onClick={run}>
            {tn(files.length, "Save 1 file", "Save {n} files")}
          </Button>
        )}
      </footer>
    </div>
  );
}

function FileRow({ path, result, running, remove }: { path: string; result: ManyResult | null; running: boolean; remove?: () => void }) {
  const { output, error, warnings = [], inputBytes = 0 } = result ?? {};
  const why = error && (error.code === "password" ? t("Password protected, so it was left out") : error.code === "cancelled" ? t("Cancelled") : shownError(error));
  return (
    <li className="flex items-center gap-3 px-4 py-2 border-b border-line">
      <span className="w-4 shrink-0">
        {output ? <Check size={14} className="text-ok" /> : error?.code === "cancelled" ? <Minus size={14} className="text-dim" /> : error ? <TriangleAlert size={14} className="text-err" /> : running ? <span className="block w-2 h-2 bg-accent animate-pulse" /> : null}
      </span>
      <div className="flex-1 min-w-0 flex flex-col">
        <span className="truncate text-[12px]" title={path}>
          {basename(path)}
        </span>
        {why && <span className={cx("text-[11px] [overflow-wrap:anywhere]", error.code === "cancelled" ? "text-dim" : "text-err")}>{why}</span>}
        {output && (
          <span className="truncate num text-[11px] text-dim" title={output.path}>
            → {basename(output.path)}
          </span>
        )}
        {warnings.map((w) => (
          <span key={w} className="text-[11px] text-warn">
            {tm(w)}
          </span>
        ))}
      </div>
      {output && (
        <span className="num text-[11px] text-muted whitespace-nowrap">
          {formatBytes(inputBytes)} → {formatBytes(output.bytes)} <span className={output.bytes < inputBytes ? "text-ok" : "text-dim"}>{formatDelta(inputBytes, output.bytes)}</span>
        </span>
      )}
      {remove && (
        <IconButton label={t("Take off the list")} onClick={remove}>
          <X size={12} strokeWidth={1.5} />
        </IconButton>
      )}
    </li>
  );
}
