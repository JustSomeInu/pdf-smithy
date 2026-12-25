// The stamp on exported pages: a word or a logo, and how it looks.
import { useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { ImageUp } from "lucide-react";
import { api } from "../../lib/api";
import { useWorkspace } from "../../lib/context";
import { t, tn } from "../../lib/i18n";
import { parsePageRanges } from "../../lib/ranges";
import { defaultStamp, stampedPages, stampShows, STAMP_COLORS, STAMP_POSITIONS, type StampColor, type StampPosition, type StampSettings } from "../../lib/stamp";
import { Button, Chip, Panel, Segmented, Slider, cx } from "../ui/controls";

export function StampPanel() {
  const { state, dispatch } = useWorkspace();
  const saved = state.settings.stamp;
  const [last, setLast] = useState<StampSettings | null>(null);
  const stamp = saved ?? last ?? defaultStamp(t("DRAFT"));
  const put = (s: StampSettings | null) => dispatch({ type: "settings", patch: { stamp: s } });
  const total = state.pages.length;
  const n = stampShows(saved) ? stampedPages(saved, total).length : 0;
  // The pages chosen in the grid, or the one being looked at.
  const chosen = state.pages.flatMap((p, i) => ((state.selected.length ? state.selected.includes(p.id) : p.id === state.activePage) ? [i + 1] : [])).join(", ");
  return (
    <Panel title={t("Stamp")} note={!saved ? t("off") : n ? tn(n, "1 page", "{n} pages") : t("no pages")} defaultOpen={false}>
      <Chip checked={!!saved} onChange={(on) => (setLast(stamp), put(on ? stamp : null))}>
        {t("Put a word or logo on the pages")}
      </Chip>
      <div className={cx("flex flex-col gap-3", !saved && "off")}>
        <StampFields stamp={stamp} set={(patch) => put({ ...stamp, ...patch })} disabled={!saved} selection={chosen} total={total} />
      </div>
    </Panel>
  );
}

/** Without `selection`, the pages are those of files that are not open. */
export function StampFields({ stamp, set, disabled, selection, total = 99999 }: { stamp: StampSettings; set: (patch: Partial<StampSettings>) => void; disabled?: boolean; selection?: string; total?: number }) {
  const { fail } = useWorkspace();
  const [bad, setBad] = useState("");
  // Typed page numbers that are not right yet stay here.
  const [typed, setTyped] = useState<string | null>(null);
  const error = typed !== null ? parsePageRanges(typed, total).error : undefined;

  const pickLogo = async () => {
    const path = await open({ title: t("Choose a logo"), filters: [{ name: t("Pictures"), extensions: ["png", "jpg", "jpeg", "PNG", "JPG", "JPEG"] }] });
    if (typeof path !== "string") return;
    try {
      set({ kind: "image", image: await api.importSignature(path, false) });
    } catch (e) {
      fail(e, { files: [path] });
    }
  };
  const setText = (text: string) => {
    set({ text });
    api.unsupportedChars(text).then(setBad, () => {});
  };
  const setPages = (pages: string) => {
    setTyped(pages);
    if (!parsePageRanges(pages, total).error) set({ pages });
  };

  return (
    <>
      <Segmented<StampSettings["kind"]>
        ariaLabel={t("What to stamp")}
        size="sm"
        value={stamp.kind}
        onChange={(kind) => (kind === "image" && !stamp.image ? void pickLogo() : set({ kind }))}
        options={[
          { value: "text", label: t("Text"), disabled },
          { value: "image", label: t("Logo"), disabled },
        ]}
      />
      {stamp.kind === "text" ? (
        <div className="flex flex-col gap-1">
          <input type="text" className={cx("field !font-sans", bad && "!border-err")} aria-label={t("Text of the stamp")} maxLength={60} disabled={disabled} value={stamp.text} onChange={(e) => setText(e.target.value)} />
          {bad && (
            <span role="alert" className="text-[11px] text-err">
              {t("Cannot be printed: {bad}", { bad })}
            </span>
          )}
        </div>
      ) : (
        <div className="flex items-center gap-3">
          {stamp.image && <img src={stamp.image.url} alt="" className="h-10 max-w-[140px] object-contain bg-white rounded-xs p-1" />}
          <Button size="sm" disabled={disabled} onClick={pickLogo}>
            <ImageUp size={12} strokeWidth={1.5} /> {t("Choose a logo…")}
          </Button>
        </div>
      )}
      <div className="grid grid-cols-2 gap-2">
        <label className="flex flex-col gap-1">
          <span className="label">{t("Position")}</span>
          <select className="field !font-sans cursor-pointer" disabled={disabled} value={stamp.position} onChange={(e) => set({ position: e.target.value as StampPosition })}>
            {STAMP_POSITIONS.map(([v, text]) => (
              <option key={v} value={v}>
                {t(text)}
              </option>
            ))}
          </select>
        </label>
        {stamp.kind === "text" && (
          <label className="flex flex-col gap-1">
            <span className="label">{t("Colour")}</span>
            <select className="field !font-sans cursor-pointer" disabled={disabled} value={stamp.color} onChange={(e) => set({ color: e.target.value as StampColor })}>
              {Object.entries(STAMP_COLORS).map(([v, { label }]) => (
                <option key={v} value={v}>
                  {t(label)}
                </option>
              ))}
            </select>
          </label>
        )}
      </div>
      <Slider label={t("Size")} value={stamp.size} min={5} max={100} unit="%" onChange={(size) => set({ size })} />
      <Slider label={t("Opacity")} value={stamp.opacity} min={5} max={100} unit="%" onChange={(opacity) => set({ opacity })} />
      <div className="flex flex-col gap-1.5">
        <span className="label">{t("Pages")}</span>
        <Segmented<"all" | "some">
          ariaLabel={t("Pages to stamp")}
          size="sm"
          value={stamp.pages === null ? "all" : "some"}
          onChange={(v) => (setTyped(null), set({ pages: v === "all" ? null : selection || "1" }))}
          options={[
            { value: "all", label: t("All"), disabled },
            { value: "some", label: t("Only some"), disabled },
          ]}
        />
        {stamp.pages !== null && (
          <>
            <div className="flex items-center gap-2">
              <input type="text" className={cx("field", error && "!border-err")} aria-label={t("Pages to stamp")} placeholder="1-3, 7, 10-" disabled={disabled} value={typed ?? stamp.pages} onChange={(e) => setPages(e.target.value)} spellCheck={false} />
              {selection && (
                <Button size="sm" variant="ghost" className="shrink-0" disabled={disabled} onClick={() => (setTyped(null), set({ pages: selection }))}>
                  {t("Take selection")}
                </Button>
              )}
            </div>
            {error ? (
              <span role="alert" className="text-[11px] text-err">
                {error}
              </span>
            ) : (
              <span className="text-[11px] text-dim">{selection === undefined ? t("Counted in each file.") : t("Page numbers in the current order.")}</span>
            )}
          </>
        )}
      </div>
    </>
  );
}
