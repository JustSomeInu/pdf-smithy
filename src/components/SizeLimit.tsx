// "Fit under … MB": presets and a number of one's own.
import { useState } from "react";
import { useWorkspace } from "../lib/context";
import { t } from "../lib/i18n";
import { SIZE_LIMITS } from "../lib/store";

export function SizeLimit() {
  const { state, dispatch } = useWorkspace();
  const mb = state.settings.maxMb;
  const [custom, setCustom] = useState(mb !== null && !SIZE_LIMITS.includes(mb));
  const set = (maxMb: number | null) => dispatch({ type: "settings", patch: { maxMb } });
  const own = mb !== null && (custom || !SIZE_LIMITS.includes(mb));
  return (
    <div className="flex items-center gap-2" title={t("Makes pictures coarser, step by step, until each file is no larger than this. Text stays sharp.")}>
      <select
        aria-label={t("Largest file size")}
        className="field !w-auto !py-1.5 !font-sans cursor-pointer"
        value={own ? "custom" : (mb ?? "")}
        onChange={(e) => {
          const v = e.target.value;
          setCustom(v === "custom");
          set(v === "custom" ? (mb ?? 20) : v ? Number(v) : null);
        }}
      >
        <option value="">{t("Any size")}</option>
        {SIZE_LIMITS.map((n) => (
          <option key={n} value={n}>
            {t("Under {n} MB", { n })}
          </option>
        ))}
        <option value="custom">{t("Under … MB")}</option>
      </select>
      {own && (
        <label className="flex items-center gap-1.5 text-[12px] text-muted">
          <input
            type="number"
            min={0.1}
            max={5000}
            step={1}
            className="field !w-20 [color-scheme:dark]"
            aria-label={t("Largest file size in MB")}
            value={mb}
            onChange={(e) => set(Math.min(5000, Math.max(0.1, Number(e.target.value) || 0.1)))}
          />
          MB
        </label>
      )}
    </div>
  );
}
