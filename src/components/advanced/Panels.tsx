// Advanced sidebar: redactions, crop, compression, OCR, metadata and security.
import { useEffect, useRef, useState } from "react";
import { Lock, Trash2, X } from "lucide-react";
import { api, type HighlightColor, type Margins, type MetadataFields, type NumberPosition, type OcrLanguage, type PageNumbers, type PictureLayout, type RedactStyle } from "../../lib/api";
import { useWorkspace } from "../../lib/context";
import { formatMm } from "../../lib/format";
import { savedWhenDone, storeWhenDone, type WhenDone } from "../../lib/finish";
import { msg, t, tn, type Language } from "../../lib/i18n";
import { OCR_LANGUAGES, movablePictures, thumbKey, type WorkPage } from "../../lib/store";
import { SizeLimit } from "../SizeLimit";
import { HIGHLIGHT_COLORS, REDACT_STYLES } from "../marks";
import { pickFiles } from "../Toolbar";
import { Button, Chip, Panel, Segmented, Slider, cx } from "../ui/controls";

export function RedactionPanel({ page, preview, setPreview }: { page: WorkPage; preview: boolean; setPreview: (v: boolean) => void }) {
  const { state, dispatch } = useWorkspace();
  const total = state.pages.reduce((n, p) => n + p.redactions.length, 0);
  return (
    <Panel title={t("Redactions")} note={t("{n} on page · {total} total", { n: page.redactions.length, total })} accent="err">
      <p className="text-[11px] text-muted">
        {t("Text, images and drawings under each box are removed from the PDF first. Then the box is covered.")}
      </p>
      <div className="flex flex-col gap-1.5">
        <span className="label">{t("Cover new boxes with")}</span>
        <Segmented<RedactStyle>
          ariaLabel={t("Redaction style")}
          size="sm"
          value={state.settings.redactStyle}
          onChange={(v) => dispatch({ type: "settings", patch: { redactStyle: v } })}
          options={REDACT_STYLES.map((s) => ({ value: s.value, label: t(s.label), note: t(s.note) }))}
        />
        {state.settings.redactStyle !== "black" && (
          <p className="text-[11px] text-warn">
            {t("Underlying content is still removed, but the cover shows a coarse picture of it. Use a black box when nothing about the shape may show.")}
          </p>
        )}
      </div>
      {page.redactions.length === 0 ? (
        <p className="num text-[11px] text-dim">{t("No boxes on this page. Pick “Redact Area” and drag on the page.")}</p>
      ) : (
        <ul className="flex flex-col border border-line divide-y divide-line">
          {page.redactions.map((r, i) => (
            <li key={i} className="flex items-center gap-2 px-2 py-1.5">
              <span className="num text-[11px] text-err font-semibold w-6">R{i + 1}</span>
              <span className="num text-[11px] text-muted flex-1">
                {(r.x * 100).toFixed(1)},{(r.y * 100).toFixed(1)} · {(r.w * 100).toFixed(1)}×{(r.h * 100).toFixed(1)}%
              </span>
              <select
                aria-label={t("Style of redaction {n}", { n: i + 1 })}
                className="field !w-auto !min-h-0 !py-0.5 !pl-2 !text-[11px] !font-sans cursor-pointer"
                value={r.style}
                onChange={(e) => dispatch({ type: "setRedactionStyle", id: page.id, index: i, style: e.target.value as RedactStyle })}
              >
                {REDACT_STYLES.map((s) => (
                  <option key={s.value} value={s.value}>
                    {t(s.label)}
                  </option>
                ))}
              </select>
              <button className="text-muted hover:text-err" aria-label={t("Remove redaction {n}", { n: i + 1 })} onClick={() => dispatch({ type: "removeRedaction", id: page.id, index: i })}>
                <X size={14} strokeWidth={1.5} />
              </button>
            </li>
          ))}
        </ul>
      )}
      <div className="flex items-center gap-2">
        <Chip checked={preview} onChange={setPreview} tone="err">
          {t("Preview masks")}
        </Chip>
        <Button size="sm" variant="danger" className="ml-auto" disabled={!page.redactions.length} onClick={() => dispatch({ type: "clearRedactions", id: page.id })}>
          <Trash2 size={12} strokeWidth={1.5} /> {t("Clear page")}
        </Button>
      </div>
    </Panel>
  );
}

export function HighlightPanel({ page }: { page: WorkPage }) {
  const { state, dispatch } = useWorkspace();
  const total = state.pages.reduce((n, p) => n + p.highlights.length, 0);
  const colors = Object.keys(HIGHLIGHT_COLORS) as HighlightColor[];
  return (
    <Panel title={t("Highlights")} note={t("{n} on page · {total} total", { n: page.highlights.length, total })} accent="warn">
      <p className="text-[11px] text-muted">{t("A marker stroke painted onto the page. Text underneath stays readable and selectable.")}</p>
      <div className="flex items-center gap-2">
        <span className="label">{t("Colour")}</span>
        {colors.map((c) => (
          <button
            key={c}
            type="button"
            aria-label={t(COLOR_NAMES[c])}
            title={t(COLOR_NAMES[c])}
            aria-pressed={state.settings.highlightColor === c}
            onClick={() => dispatch({ type: "settings", patch: { highlightColor: c } })}
            className={cx("w-6 h-6 rounded-xs border-2", state.settings.highlightColor === c ? "border-text" : "border-transparent")}
            style={{ background: HIGHLIGHT_COLORS[c] }}
          />
        ))}
      </div>
      {page.highlights.length === 0 ? (
        <p className="num text-[11px] text-dim">{t("No highlights on this page. Pick “Highlight” and drag over text.")}</p>
      ) : (
        <ul className="flex flex-col border border-line divide-y divide-line">
          {page.highlights.map((h, i) => (
            <li key={i} className="flex items-center gap-2 px-2 py-1.5">
              <span className="w-2.5 h-2.5 rounded-xs" style={{ background: HIGHLIGHT_COLORS[h.color] }} />
              <span className="num text-[11px] text-warn font-semibold w-6">H{i + 1}</span>
              <span className="num text-[11px] text-muted flex-1">
                {(h.x * 100).toFixed(1)},{(h.y * 100).toFixed(1)} · {(h.w * 100).toFixed(1)}×{(h.h * 100).toFixed(1)}%
              </span>
              <button className="text-muted hover:text-err" aria-label={t("Remove highlight {n}", { n: i + 1 })} onClick={() => dispatch({ type: "removeHighlight", id: page.id, index: i })}>
                <X size={14} strokeWidth={1.5} />
              </button>
            </li>
          ))}
        </ul>
      )}
      <div className="flex">
        <Button size="sm" className="ml-auto" disabled={!page.highlights.length} onClick={() => dispatch({ type: "clearHighlights", id: page.id })}>
          <Trash2 size={12} strokeWidth={1.5} /> {t("Clear page")}
        </Button>
      </div>
    </Panel>
  );
}

const COLOR_NAMES: Record<HighlightColor, string> = { yellow: msg("yellow"), green: msg("green"), pink: msg("pink"), blue: msg("blue") };
const SIDES: Record<keyof Margins, string> = { top: msg("top"), right: msg("right"), bottom: msg("bottom"), left: msg("left") };
const ZERO: Margins = { top: 0, right: 0, bottom: 0, left: 0 };

export function CropPanel({ page, draft, setDraft }: { page: WorkPage; draft: Margins; setDraft: (m: Margins) => void }) {
  const { state, dispatch } = useWorkspace();
  const [symmetric, setSymmetric] = useState(true);
  const info = state.sources[page.sourceId]?.pages[page.pageIndex];
  const set = (k: keyof Margins, pct: number) => {
    const v = Math.min(45, Math.max(0, pct)) / 100;
    setDraft(symmetric ? { top: v, right: v, bottom: v, left: v } : { ...draft, [k]: v });
  };
  const hasDraft = draft.top + draft.right + draft.bottom + draft.left > 0;
  return (
    <Panel title={t("Crop margins")} note={page.crop ? t("cropped") : undefined}>
      <div className="grid grid-cols-2 gap-2">
        {(["top", "right", "bottom", "left"] as const).map((k) => (
          <label key={k} className="flex items-center gap-2">
            <span className="label w-14 shrink-0">{t(SIDES[k])}</span>
            <input
              type="number"
              min={0}
              max={45}
              step={0.5}
              className="field"
              value={+(draft[k] * 100).toFixed(1)}
              onChange={(e) => set(k, Number(e.target.value))}
            />
            <span className="num text-[11px] text-dim">%</span>
          </label>
        ))}
      </div>
      {info && hasDraft && (
        <p className="num text-[11px] text-muted">
          {t("Result {size}", { size: formatMm(info.widthPt * (1 - draft.left - draft.right), info.heightPt * (1 - draft.top - draft.bottom)) })}
        </p>
      )}
      <Chip checked={symmetric} onChange={setSymmetric}>
        {t("Symmetric")}
      </Chip>
      <div className="flex flex-wrap gap-2">
        <Button size="sm" disabled={!hasDraft} onClick={() => dispatch({ type: "setCrop", ids: [page.id], crop: draft })}>
          {t("Apply to page")}
        </Button>
        <Button size="sm" disabled={!hasDraft} onClick={() => dispatch({ type: "setCrop", ids: state.pages.map((p) => p.id), crop: draft })}>
          {t("Apply to all")}
        </Button>
        <Button
          size="sm"
          variant="ghost"
          onClick={() => {
            setDraft(ZERO);
            dispatch({ type: "setCrop", ids: [page.id], crop: null });
          }}
        >
          {t("Reset")}
        </Button>
      </div>
    </Panel>
  );
}

export function PicturesPanel() {
  const { state, dispatch, fail } = useWorkspace();
  const layout = state.settings.pictures;
  const [moving, setMoving] = useState(false);
  const applied = useRef(layout);
  const pictures = Object.values(state.sources).filter((s) => s.picture).length;
  const movable = movablePictures(state);

  // The slider moves in many steps; the pages follow when it rests.
  useEffect(() => {
    if (applied.current === layout) return;
    const timer = setTimeout(async () => {
      applied.current = layout;
      if (!movable.length) return;
      setMoving(true);
      try {
        dispatch({ type: "replaceSources", sources: await api.relayoutPictures(movable, layout) });
      } catch (e) {
        fail(e);
      } finally {
        setMoving(false);
      }
    }, 300);
    return () => clearTimeout(timer);
  }, [layout]);

  const set = (patch: Partial<PictureLayout>) => dispatch({ type: "settings", patch: { pictures: { ...layout, ...patch } } });
  return (
    <Panel title={t("Photos and scans")} note={pictures ? String(pictures) : undefined} defaultOpen={false}>
      {/* Nothing can be drawn on a page while it changes its size. */}
      {moving && <div className="fixed inset-0 z-50 cursor-progress" />}
      <div className="flex flex-col gap-1.5">
        <span className="label">{t("Page size")}</span>
        <Segmented<PictureLayout["page"]>
          ariaLabel={t("Page size of photos")}
          size="sm"
          value={layout.page}
          onChange={(page) => set({ page })}
          options={[
            { value: "a4", label: "A4" },
            { value: "letter", label: "Letter" },
            { value: "fit", label: t("Like the photo") },
          ]}
        />
      </div>
      {layout.page !== "fit" && <Slider label={t("Margin")} value={layout.marginMm} min={0} max={50} unit="mm" onChange={(marginMm) => set({ marginMm })} />}
      <p className="text-[11px] text-dim">{t("Applies to photos (JPEG, PNG) added as pages. Location and other camera details are left out.")}</p>
      {pictures > movable.length && <p className="text-[11px] text-warn">{t("Photos you have already marked, cropped or read with OCR keep their page.")}</p>}
    </Panel>
  );
}

const NUMBER_POSITIONS: [NumberPosition, string][] = [
  ["bottomCenter", msg("Bottom centre")],
  ["bottomRight", msg("Bottom right")],
  ["bottomLeft", msg("Bottom left")],
  ["topCenter", msg("Top centre")],
  ["topRight", msg("Top right")],
  ["topLeft", msg("Top left")],
];

const DEFAULT_NUMBERS: PageNumbers = { position: "bottomCenter", start: 1, showTotal: false, skipFirst: false };

export function PageNumbersPanel() {
  const { state, dispatch } = useWorkspace();
  const saved = state.settings.pageNumbers;
  const [last, setLast] = useState(saved ?? DEFAULT_NUMBERS);
  const n = saved ?? last;
  const put = (pageNumbers: PageNumbers | null) => dispatch({ type: "settings", patch: { pageNumbers } });
  const set = (patch: Partial<PageNumbers>) => {
    setLast({ ...n, ...patch });
    put({ ...n, ...patch });
  };
  const exported = state.settings.outputMode === "extract" ? state.selected.length : state.pages.length;
  const end = exported - (n.skipFirst ? 1 : 0) + n.start - 1;
  const label = (i: number) => (n.showTotal ? `${i} / ${end}` : `${i}`);
  return (
    <Panel title={t("Page numbers")} note={saved ? (end >= n.start ? `${label(n.start)} … ${label(end)}` : t("no pages")) : t("off")} defaultOpen={false}>
      <Chip checked={!!saved} onChange={(v) => put(v ? n : null)}>
        {t("Print page numbers on export")}
      </Chip>
      <div className={cx("flex flex-col gap-3", !saved && "off")}>
        <div className="grid grid-cols-[1fr_90px] gap-2">
          <label className="flex flex-col gap-1">
            <span className="label">{t("Position")}</span>
            <select className="field !font-sans cursor-pointer" disabled={!saved} value={n.position} onChange={(e) => set({ position: e.target.value as NumberPosition })}>
              {NUMBER_POSITIONS.map(([v, text]) => (
                <option key={v} value={v}>
                  {t(text)}
                </option>
              ))}
            </select>
          </label>
          <label className="flex flex-col gap-1">
            <span className="label">{t("Start at")}</span>
            <input
              type="number"
              min={0}
              max={99999}
              step={1}
              className="field [color-scheme:dark]"
              disabled={!saved}
              value={n.start}
              onChange={(e) => set({ start: Math.min(99999, Math.max(0, Math.floor(Number(e.target.value)) || 0)) })}
            />
          </label>
        </div>
        <div className="flex flex-wrap gap-2">
          <Chip checked={n.showTotal} onChange={(v) => set({ showTotal: v })}>
            {t("Show total")}
          </Chip>
          <Chip checked={n.skipFirst} onChange={(v) => set({ skipFirst: v })}>
            {t("Skip first page")}
          </Chip>
        </div>
      </div>
    </Panel>
  );
}

export function CompressionPanel() {
  const { state, dispatch } = useWorkspace();
  const s = state.settings;
  const set = (patch: Partial<typeof s>) => dispatch({ type: "settings", patch });
  const on = s.compression !== "off";
  return (
    <Panel title={t("Compression & optimization")} note={on ? `${s.dpi} DPI · Q${s.quality}` : t("off")}>
      <Chip checked={on} onChange={(v) => set({ compression: v ? "custom" : "off" })}>
        {t("Recompress images")}
      </Chip>
      <div className={cx("flex flex-col gap-3", !on && "off")}>
        <Slider label={t("Highest resolution")} value={s.dpi} min={72} max={300} unit="DPI" onChange={(v) => set({ dpi: v, compression: "custom" })} />
        <Slider label={t("JPEG quality")} value={s.quality} min={1} max={100} onChange={(v) => set({ quality: v, compression: "custom" })} />
      </div>
      <SizeLimit />
      <div className="flex flex-col gap-2">
        <Chip checked={s.grayscale} onChange={(v) => set({ grayscale: v })}>
          {t("Convert images to grayscale")}
        </Chip>
        <Chip checked={s.stripAnnotations} onChange={(v) => set({ stripAnnotations: v })}>
          {t("Remove comments and form fields")}
        </Chip>
        <Chip checked={s.cleanUnused} onChange={(v) => set({ cleanUnused: v })} title={t("Prunes unreachable objects, renumbers, writes object streams and a linearized file")}>
          {t("Clean up unused parts")}
        </Chip>
      </div>
      <p className="text-[11px] text-dim">{t("Only pictures are touched; text, fonts and bookmarks stay as they are.")}</p>
    </Panel>
  );
}

export function OcrPanel({
  page,
  modelsReady,
  modelProgress,
  running,
  onDownload,
  onRunPage,
  onRunScanned,
  onCancel,
  drawerOpen,
  setDrawerOpen,
}: {
  page: WorkPage;
  modelsReady: boolean;
  modelProgress: string | null;
  running: string | null;
  onDownload: () => void;
  onRunPage: () => void;
  onRunScanned: () => void;
  onCancel: () => void;
  drawerOpen: boolean;
  setDrawerOpen: (v: boolean) => void;
}) {
  const { state, dispatch, pdfium } = useWorkspace();
  const done = Object.keys(state.ocr).length;
  const scanned = state.pages.filter((p) => !state.sources[p.sourceId]?.pages[p.pageIndex]?.hasText).length;
  const entry = state.ocr[thumbKey(page.sourceId, page.pageIndex)];
  const language = OCR_LANGUAGES.find((l) => l.value === state.settings.ocrLanguage) ?? OCR_LANGUAGES[0];
  return (
    <Panel title={t("Offline OCR")} note={tn(done, "1 page recognized", "{n} pages recognized")} accent="warn">
      <div className="flex flex-col gap-1.5">
        <span className="label">{t("Language of the scans")}</span>
        <Segmented<OcrLanguage>
          ariaLabel={t("OCR language")}
          value={state.settings.ocrLanguage}
          onChange={(v) => dispatch({ type: "settings", patch: { ocrLanguage: v } })}
          options={OCR_LANGUAGES.map((l) => ({ value: l.value, label: t(l.label), note: t(l.note) }))}
        />
      </div>
      <p className="num text-[11px] text-muted">
        {t("Models")} {modelsReady ? <span className="text-ok">{t("ready")}</span> : <span className="text-warn">{t("not downloaded")}</span>}
      </p>
      {!modelsReady && (
        <Button size="sm" onClick={onDownload} disabled={!!modelProgress}>
          {modelProgress ?? t("Download models (~{n} MB, once)", { n: language.downloadMb })}
        </Button>
      )}
      <div className="flex flex-wrap gap-2">
        <Button size="sm" disabled={!pdfium || !!running} onClick={onRunPage}>
          {t("OCR current page")}
        </Button>
        <Button size="sm" disabled={!pdfium || !!running || scanned === 0} onClick={onRunScanned}>
          {t("OCR scanned pages ({n})", { n: scanned })}
        </Button>
        {running && (
          <Button size="sm" variant="danger" onClick={onCancel}>
            {t("Stop")}
          </Button>
        )}
      </div>
      {running && <p className="num text-[11px] text-accent">{running}</p>}
      <div className="flex flex-wrap gap-2">
        <Chip checked={drawerOpen} onChange={setDrawerOpen}>
          {t("Show text side-by-side")}
        </Chip>
        <Chip checked={state.settings.autoOcr} onChange={(v) => dispatch({ type: "settings", patch: { autoOcr: v } })}>
          {t("Auto-OCR on export")}
        </Chip>
      </div>
      {entry && <p className="num text-[11px] text-dim">{tn(entry.result.words.length, "This page: 1 word", "This page: {n} words")} · {entry.inject ? t("goes into the export") : t("left out of the export")}</p>}
    </Panel>
  );
}

const FIELDS: [keyof MetadataFields, string][] = [
  ["title", msg("Title")],
  ["author", msg("Author")],
  ["subject", msg("Subject")],
  ["keywords", msg("Keywords")],
  ["creator", msg("Creator")],
  ["producer", msg("Producer")],
];

export function MetadataPanel({ page }: { page: WorkPage }) {
  const { state, dispatch } = useWorkspace();
  const src = state.sources[page.sourceId];
  const s = state.settings;
  const edits = s.metadataEdits ?? {};
  const md = src?.metadata;
  const setField = (k: keyof MetadataFields, v: string) => dispatch({ type: "settings", patch: { metadataEdits: { ...edits, [k]: v } } });
  return (
    <Panel title={t("Metadata inspector")} note={md ? t("{n} found", { n: md.foundCount }) : undefined} accent={md && md.foundCount > 0 ? "warn" : undefined} defaultOpen={false}>
      {md && (
        <div className="flex flex-wrap gap-1.5 num text-[11px]">
          <span className={cx("px-1.5 py-px border", md.hasInfo ? "border-warn/50 text-warn" : "border-line text-dim")}>INFO</span>
          <span className={cx("px-1.5 py-px border", md.hasXmp ? "border-warn/50 text-warn" : "border-line text-dim")}>XMP</span>
          {md.hasForms && <span className="px-1.5 py-px border border-line-strong text-muted">ACROFORM</span>}
          {md.wasEncrypted && <span className="px-1.5 py-px border border-line-strong text-muted">{t("WAS ENCRYPTED")}</span>}
          <span className="text-dim truncate">{src.name}</span>
        </div>
      )}
      {FIELDS.map(([k, label]) => (
        <label key={k} className="flex flex-col gap-1">
          <span className="label">{t(label)}</span>
          <input
            type="text"
            className="field"
            placeholder={md?.fields[k] ?? "—"}
            value={edits[k] ?? ""}
            onChange={(e) => setField(k, e.target.value)}
            spellCheck={false}
          />
        </label>
      ))}
      <div className="grid grid-cols-[auto_1fr] gap-x-3 gap-y-1 num text-[11px]">
        <span className="text-dim">{t("Created")}</span>
        <span className="text-muted">{md?.fields.creationDate ?? "—"}</span>
        <span className="text-dim">{t("Modified")}</span>
        <span className="text-muted">{md?.fields.modDate ?? "—"}</span>
      </div>
      <p className="text-[11px] text-dim">{t("Grey texts are what the file says now. What you type is written into the exported file.")}</p>
      <div className="flex items-center gap-2">
        <Chip checked={s.stripMetadata} title={t("Removes title, author, dates and the program from the file details. Bookmarks of merged files are called Part 1, Part 2 … instead of by file name; other bookmark titles stay")} onChange={(v) => dispatch({ type: "settings", patch: { stripMetadata: v } })}>
          {t("Remove document details")}
        </Chip>
        <Button size="sm" variant="ghost" className="ml-auto" disabled={!s.metadataEdits} onClick={() => dispatch({ type: "settings", patch: { metadataEdits: null } })}>
          {t("Reset edits")}
        </Button>
      </div>
    </Panel>
  );
}

export function WhenDonePanel() {
  const [want, setWant] = useState(savedWhenDone);
  const set = (patch: Partial<WhenDone>) => {
    const next = { ...want, ...patch };
    setWant(next);
    storeWhenDone(next);
  };
  return (
    <Panel title={t("When finished")} note={want.sound || want.openFolder || want.sleep ? undefined : t("off")} defaultOpen={false}>
      <div className="flex flex-wrap gap-2">
        <Chip checked={want.sound} onChange={(sound) => set({ sound })}>
          {t("Play a sound")}
        </Chip>
        <Chip checked={want.openFolder} onChange={(openFolder) => set({ openFolder })}>
          {t("Open the folder")}
        </Chip>
        <Chip checked={want.sleep} onChange={(sleep) => set({ sleep })} title={t("Only after a successful export, with 30 seconds to cancel")}>
          {t("Put the computer to sleep")}
        </Chip>
      </div>
    </Panel>
  );
}

export function SecurityPanel() {
  const { state, dispatch, openPaths } = useWorkspace();
  const pw = state.settings.password ?? { user: "", owner: "", allowPrint: true, allowCopy: true };
  const set = (patch: Partial<typeof pw>) => dispatch({ type: "settings", patch: { password: { ...pw, ...patch } } });
  const [unlock, setUnlock] = useState("");
  const active = !!(pw.user || pw.owner);
  return (
    <Panel title={t("Password protection")} note={active ? "AES-256" : t("off")} defaultOpen={false}>
      <label className="flex flex-col gap-1">
        <span className="label">{t("User password (to open)")}</span>
        <input type="password" className="field" value={pw.user} onChange={(e) => set({ user: e.target.value })} autoComplete="new-password" />
      </label>
      <label className="flex flex-col gap-1">
        <span className="label">{t("Owner password (permissions)")}</span>
        <input type="password" className="field" value={pw.owner} onChange={(e) => set({ owner: e.target.value })} autoComplete="new-password" />
      </label>
      <div className="flex flex-wrap gap-2">
        <Chip checked={pw.allowPrint} onChange={(v) => set({ allowPrint: v })}>
          {t("Allow printing")}
        </Chip>
        <Chip checked={pw.allowCopy} onChange={(v) => set({ allowCopy: v })}>
          {t("Allow copying")}
        </Chip>
      </div>
      <div className="border-t border-line pt-3 flex flex-col gap-2">
        <span className="label">{t("Open a locked PDF")}</span>
        <div className="flex gap-2">
          <input type="password" className="field" placeholder={t("password")} value={unlock} onChange={(e) => setUnlock(e.target.value)} />
          <Button
            size="sm"
            disabled={!unlock}
            onClick={async () => {
              const paths = await pickFiles(true);
              if (paths.length) await openPaths(paths, unlock);
              setUnlock("");
            }}
          >
            <Lock size={12} strokeWidth={1.5} /> {t("Open")}
          </Button>
        </div>
      </div>
    </Panel>
  );
}

export function LanguagePanel() {
  const { language, setLanguage, updateNotice, setUpdateNotice } = useWorkspace();
  return (
    <Panel title={t("Language")} defaultOpen={false}>
      <div className="flex">
        <Segmented<Language>
          ariaLabel={t("Language of the app")}
          size="sm"
          value={language}
          onChange={setLanguage}
          options={[
            { value: "auto", label: t("Automatic") },
            { value: "en", label: "English" },
            { value: "de", label: "Deutsch" },
          ]}
        />
      </div>
      <div className="flex" title={t("Asks GitHub once at each start. Nothing is installed.")}>
        <Chip checked={updateNotice} onChange={setUpdateNotice}>
          {t("Tell me about new versions")}
        </Chip>
      </div>
    </Panel>
  );
}
