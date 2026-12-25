import { useState, type FormEvent } from "react";
import { RotateCcw, RotateCw, Copy, Trash2 } from "lucide-react";
import { useWorkspace } from "../../lib/context";
import { parsePageRanges } from "../../lib/ranges";
import { BlankPageButton } from "../BlankPageButton";
import { Button, cx } from "../ui/controls";
import { t } from "../../lib/i18n";

export function SelectionBar() {
  const { state, dispatch } = useWorkspace();
  const n = state.selected.length;
  const ids = state.selected;
  const [ranges, setRanges] = useState("");
  const [error, setError] = useState<string | null>(null);
  const selectRanges = (e: FormEvent) => {
    e.preventDefault();
    const r = parsePageRanges(ranges, state.pages.length);
    setError(r.error ?? null);
    if (r.indexes) dispatch({ type: "selectIndexes", indexes: r.indexes });
  };
  return (
    <div className="flex items-center gap-2 h-10 px-4 border-b border-line bg-bg">
      <span className="label mr-1">{t("Select")}</span>
      <Button size="sm" variant="ghost" onClick={() => dispatch({ type: "selectAll" })}>{t("All")}</Button>
      <Button size="sm" variant="ghost" onClick={() => dispatch({ type: "selectParity", parity: "odd" })}>{t("Odd")}</Button>
      <Button size="sm" variant="ghost" onClick={() => dispatch({ type: "selectParity", parity: "even" })}>{t("Even")}</Button>
      <Button size="sm" variant="ghost" onClick={() => dispatch({ type: "selectNone" })} disabled={!n}>{t("None")}</Button>
      <form onSubmit={selectRanges} className="flex items-center gap-2">
        <input
          type="text"
          className={cx("field !min-h-0 !h-7 !w-36 !py-1 !text-[11px]", error && "!border-err")}
          aria-label={t("Select pages by number")}
          aria-invalid={!!error}
          title={t("Page numbers and ranges in the current order. Press Enter to select.")}
          placeholder="1-3, 7, 10-"
          value={ranges}
          onChange={(e) => (setRanges(e.target.value), setError(null))}
          spellCheck={false}
        />
        {error && <span role="alert" className="text-[11px] text-err whitespace-nowrap">{error}</span>}
      </form>
      {!error && (
        <span className="num text-[11px] text-muted ml-2 whitespace-nowrap">
          <span className={n ? "text-accent" : ""}>{t("{n} selected", { n })}</span>
        </span>
      )}
      <div className="ml-auto flex items-center gap-2">
        <Button size="sm" disabled={!n} onClick={() => dispatch({ type: "rotate", ids, delta: -90 })}>
          <RotateCcw size={12} strokeWidth={1.5} /> 90°
        </Button>
        <Button size="sm" disabled={!n} onClick={() => dispatch({ type: "rotate", ids, delta: 90 })}>
          <RotateCw size={12} strokeWidth={1.5} /> 90°
        </Button>
        <BlankPageButton after={state.pages.filter((p) => ids.includes(p.id)).pop()?.id ?? null} />
        <Button size="sm" disabled={!n} aria-label={t("Duplicate")} title={t("Duplicate")} onClick={() => dispatch({ type: "duplicate", ids })}>
          <Copy size={12} strokeWidth={1.5} /> <span className="max-[1100px]:hidden">{t("Duplicate")}</span>
        </Button>
        <Button size="sm" variant="danger" disabled={!n} aria-label={t("Delete")} title={t("Delete")} onClick={() => dispatch({ type: "delete", ids })}>
          <Trash2 size={12} strokeWidth={1.5} /> <span className="max-[1100px]:hidden">{t("Delete")}</span>
        </Button>
      </div>
    </div>
  );
}
