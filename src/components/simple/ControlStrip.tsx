// Streamlined Simple-mode controls: output mode, compression preset, privacy/OCR toggles.
import { useWorkspace } from "../../lib/context";
import { COMPRESSION_PRESETS, OCR_LANGUAGES, type CompressionPreset } from "../../lib/store";
import type { OcrLanguage, OutputMode } from "../../lib/api";
import { WorkspaceSizeLimit } from "../SizeLimit";
import { Chip, Segmented } from "../ui/controls";
import { t, tn } from "../../lib/i18n";

export function ControlStrip() {
  const { state, dispatch } = useWorkspace();
  const s = state.settings;
  const set = (patch: Partial<typeof s>) => dispatch({ type: "settings", patch });
  const compressionOptions = (Object.keys(COMPRESSION_PRESETS) as Exclude<CompressionPreset, "custom">[]).map((k) => ({
    value: k as CompressionPreset,
    label: t(COMPRESSION_PRESETS[k].label),
    note: t(COMPRESSION_PRESETS[k].note),
  }));
  if (s.compression === "custom") compressionOptions.push({ value: "custom", label: t("Custom"), note: `${s.dpi} DPI / Q${s.quality}` });

  return (
    <div className="flex flex-wrap items-start gap-x-8 gap-y-3 px-4 py-3 border-t border-line bg-panel">
      <div className="flex flex-col gap-1.5">
        <span className="label">{t("Result")}</span>
        <div className="flex items-stretch gap-2">
          <Segmented<OutputMode>
            ariaLabel={t("Result")}
            value={s.outputMode}
            onChange={(v) => set({ outputMode: v })}
            options={[
              { value: "merge", label: t("Merge"), note: t("one PDF") },
              { value: "split", label: t("Split"), note: tn(s.splitEvery, "one file per page", "every {n} pages") },
              { value: "extract", label: t("Extract"), note: t("{n} selected", { n: state.selected.length }) },
            ]}
          />
          {s.outputMode === "split" && (
            <label className="flex items-center gap-2 text-[12px] text-muted" title={t("How many pages go into each file")}>
              <input
                type="number"
                min={1}
                max={9999}
                step={1}
                className="field !w-16 [color-scheme:dark]"
                aria-label={t("Pages per file")}
                value={s.splitEvery}
                onChange={(e) => set({ splitEvery: Math.min(9999, Math.max(1, Math.floor(Number(e.target.value)) || 1)) })}
              />
              {tn(s.splitEvery, "page per file", "pages per file")}
            </label>
          )}
        </div>
      </div>
      <div className="flex flex-col gap-1.5">
        <span className="label">{t("Compression")}</span>
        <div className="flex items-stretch gap-2">
          <Segmented<CompressionPreset> ariaLabel={t("Compression")} value={s.compression} onChange={(v) => set({ compression: v })} options={compressionOptions} />
          <WorkspaceSizeLimit />
        </div>
      </div>
      <div className="flex flex-col gap-1.5">
        <span className="label">{t("Privacy & search")}</span>
        <div className="flex gap-2">
          <Chip checked={s.stripMetadata} onChange={(v) => set({ stripMetadata: v })} title={t("Removes title, author, dates and the program from the file details. Bookmarks of merged files are called Part 1, Part 2 … instead of by file name; other bookmark titles stay")}>
            {t("Remove document details")} <span className="text-dim text-[11px]">{t("author, dates")}</span>
          </Chip>
          <Chip checked={s.autoOcr} onChange={(v) => set({ autoOcr: v })} title={t("Reads the text in scanned pages on this computer, so it can be searched and copied")}>
            {t("Make scans searchable")}
          </Chip>
          {s.autoOcr && <select
            aria-label={t("OCR language")}
            title={t(OCR_LANGUAGES.find((l) => l.value === s.ocrLanguage)?.title ?? "")}
            className="field !w-auto !py-1.5 !font-sans cursor-pointer"
            value={s.ocrLanguage}
            onChange={(e) => set({ ocrLanguage: e.target.value as OcrLanguage })}
          >
            {OCR_LANGUAGES.map((l) => (
              <option key={l.value} value={l.value}>
                {t("Language: {name}", { name: t(l.label) })}
              </option>
            ))}
          </select>}
        </div>
      </div>
    </div>
  );
}
