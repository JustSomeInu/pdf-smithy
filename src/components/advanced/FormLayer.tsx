// Controls over the PDF's own form fields, shown with the Fill & Sign tool.
import { useRef, type ReactNode } from "react";
import { api, type FormField } from "../../lib/api";
import { useWorkspace } from "../../lib/context";
import type { PageSize } from "../../lib/placed";
import { rotateRect, type WorkPage } from "../../lib/store";
import { pct } from "../marks";
import { cx } from "../ui/controls";
import { t } from "../../lib/i18n";

const same = (a: string[], b: string[]) => a.length === b.length && a.every((v, i) => v === b[i]);

/**
 * The page image below shows each field as it will be exported. A control only covers it
 * while it has the focus, so what is typed and what is printed cannot be confused.
 */
export function FormLayer({ page, fields, size, cssPerPt, inert, onFocus }: { page: WorkPage; fields: FormField[]; size: PageSize; cssPerPt: number; inert: boolean; onFocus: () => void }) {
  const { dispatch, toast } = useWorkspace();
  // Everything typed during one visit to a field undoes together.
  const visit = useRef(0);

  const set = (f: FormField, values: string[], typing = false) =>
    dispatch({ type: "setField", sourceId: page.sourceId, key: f.key, values: same(values, f.values) ? null : values, merge: typing ? `field:${page.sourceId}:${f.key}:${visit.current}` : undefined });

  const control = (f: FormField, state: string | null, font: number): ReactNode => {
    const values = page.fields[f.key] ?? f.values;
    const text = values[0] ?? "";
    const base = {
      "aria-label": f.label,
      className: "absolute inset-0 w-full h-full m-0 px-0.5 py-0 border-0 bg-white text-black opacity-0 focus:opacity-100 outline-2 outline-accent resize-none rounded-none [color-scheme:light]",
      style: { fontSize: font, fontFamily: "var(--font-sans, inherit)", lineHeight: 1.2 },
      onFocus: () => {
        visit.current++;
        onFocus();
      },
    };
    const check = () => {
      if (!text) return;
      api
        .unsupportedChars(text)
        .then((bad) => bad && toast("error", t("These characters cannot be printed: {bad}. Change the field “{field}” before you export.", { bad, field: f.label })))
        .catch(() => undefined);
    };
    if (state !== null) {
      const on = values.includes(state);
      return (
        <button
          type="button"
          role={f.kind === "radio" ? "radio" : "checkbox"}
          aria-checked={on}
          aria-label={f.kind === "radio" ? `${f.label}: ${state}` : f.label}
          className="absolute inset-0 cursor-pointer focus-visible:outline-2 focus-visible:outline-accent"
          onFocus={onFocus}
          onClick={() => set(f, on && f.kind === "checkbox" ? [] : [state])}
        />
      );
    }
    if (f.kind === "list")
      return (
        <select {...base} multiple value={values} onChange={(e) => set(f, Array.from(e.target.selectedOptions, (o) => o.value).slice(f.multiple ? 0 : -1))}>
          {f.options.map((o) => (
            <option key={o.value} value={o.value}>
              {o.label}
            </option>
          ))}
        </select>
      );
    if (f.kind === "combo" && !f.editable)
      return (
        <select {...base} value={text} onChange={(e) => set(f, e.target.value ? [e.target.value] : [])}>
          {!f.options.some((o) => o.value === "") && <option value="">—</option>}
          {text && !f.options.some((o) => o.value === text) && <option value={text}>{text}</option>}
          {f.options.map((o) => (
            <option key={o.value} value={o.value}>
              {o.label}
            </option>
          ))}
        </select>
      );
    const type = (v: string) => set(f, v ? [v] : [], true);
    if (f.multiline) return <textarea {...base} value={text} maxLength={f.maxLen ?? undefined} spellCheck={false} onChange={(e) => type(e.target.value)} onBlur={check} />;
    const listId = f.options.length ? `options-${f.key}` : undefined;
    return (
      <>
        <input {...base} type="text" value={text} maxLength={f.maxLen ?? undefined} list={listId} spellCheck={false} autoComplete="off" onChange={(e) => type(e.target.value)} onBlur={check} />
        {listId && (
          <datalist id={listId}>
            {f.options.map((o) => (
              <option key={o.value} value={o.value}>
                {o.label}
              </option>
            ))}
          </datalist>
        )}
      </>
    );
  };

  return (
    <>
      {fields.flatMap((f) =>
        f.widgets
          .filter((w) => w.pageIndex === page.pageIndex)
          .map((w, i) => {
            const r = rotateRect(w.rect, page.rotation);
            const turn = (w.turn + page.rotation) % 360;
            const [pw, ph] = [r.w * size.w * cssPerPt, r.h * size.h * cssPerPt];
            const [uw, uh] = turn % 180 ? [ph, pw] : [pw, ph];
            const font = w.sizePt ? w.sizePt * cssPerPt : f.multiline || f.kind === "list" ? 12 * cssPerPt : Math.min(uh * 0.7, 14 * cssPerPt);
            if (f.readOnly) return <div key={`${f.key}${i}`} className="absolute border border-dashed border-dim/60 pointer-events-none" style={pct(r)} title={t("{field} (read-only)", { field: f.label })} />;
            return (
              <div
                key={`${f.key}${i}`}
                className={cx("absolute border bg-accent/10 hover:bg-accent/20 border-accent/50", inert && "pointer-events-none")}
                style={pct(r)}
                title={f.label}
                onPointerDown={(e) => e.stopPropagation()}
              >
                <div className="absolute left-1/2 top-1/2" style={{ width: uw, height: uh, transform: `translate(-50%,-50%) rotate(${turn}deg)` }}>
                  {control(f, w.state, font)}
                </div>
              </div>
            );
          }),
      )}
    </>
  );
}
